//! The production backend: llama.cpp running the bundled GGUF on this device.
//!
//! Built only with the `llama` feature. llama.cpp is compiled from the sources
//! vendored in `llama-cpp-sys-2` and linked statically; nothing is downloaded at
//! run time and the backend has no network path (`AC-AI-1`, `AC-AI-9`).
//!
//! A [`LlamaBackend`] is constructed only from a [`VerifiedModel`], so the
//! model's SHA-256 is always checked before llama.cpp maps it (`AC-AI-7`).
//! Inference runs on its own thread and streams tokens over a channel; dropping
//! the stream stops generation at the next token.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use futures::channel::mpsc;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend as Runtime;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::sampling::LlamaSampler;

use crate::backend::{InferenceBackend, TokenStream};
use crate::error::{Error, Result};
use crate::model::VerifiedModel;
use crate::prompt::Prompt;

/// Context window, in tokens. Phi-3 mini 4k is trained for 4096.
const N_CTX: u32 = 4096;
/// Prompt tokens decoded per batch.
const N_BATCH: u32 = 512;
/// Fixed sampling seed, so the same request gives the same reply (evals).
const SEED: u32 = 0x4845_4152; // "HEAR"

/// Shown when the prompt and budget do not fit the context window.
pub const TOO_LONG_MESSAGE: &str =
    "That is more text than Ember can read at once. Select a shorter passage and try again.";

/// How the backend runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlamaOptions {
    /// CPU threads for inference. Defaults to the physical core count, capped at 8.
    pub threads: i32,
    /// Layers to offload to a GPU. 0 (the default) keeps inference on the CPU;
    /// the static build carries no GPU backend, so this is reserved for a later
    /// setting (ADR-HS-009).
    pub gpu_layers: u32,
}

impl Default for LlamaOptions {
    fn default() -> Self {
        let cores = thread::available_parallelism().map_or(4, std::num::NonZero::get);
        Self {
            threads: i32::try_from(cores.min(8)).unwrap_or(4),
            gpu_layers: 0,
        }
    }
}

fn runtime() -> Result<&'static Runtime> {
    static RUNTIME: OnceLock<std::result::Result<Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            // llama.cpp logs to stderr by default; keep its output (which can
            // include prompt text at debug level) out of the terminal and logs.
            llama_cpp_2::send_logs_to_tracing(
                llama_cpp_2::LogOptions::default().with_logs_enabled(false),
            );
            Runtime::init().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| Error::ModelUnavailable(e.clone()))
}

/// llama.cpp over a verified, bundled GGUF.
pub struct LlamaBackend {
    model: Arc<LlamaModel>,
    options: LlamaOptions,
    /// llama.cpp contexts must not be created in parallel from one model, and
    /// one generation at a time is what the UI needs.
    gate: Arc<Mutex<()>>,
    name: String,
}

impl LlamaBackend {
    /// Map the verified model with llama.cpp.
    ///
    /// # Errors
    /// [`Error::ModelUnavailable`] if llama.cpp cannot initialise or load it.
    pub fn load(model: &VerifiedModel, options: LlamaOptions) -> Result<Self> {
        let rt = runtime()?;
        let params = LlamaModelParams::default().with_n_gpu_layers(options.gpu_layers);
        let loaded = LlamaModel::load_from_file(rt, model.path(), &params)
            .map_err(|e| Error::ModelUnavailable(e.to_string()))?;
        Ok(Self {
            model: Arc::new(loaded),
            options,
            gate: Arc::new(Mutex::new(())),
            name: model.lock().name.clone(),
        })
    }

    /// The model's display name from `models.lock`.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Phi-3's chat format. Phi-3 mini 4k has no system role, so the system prompt
/// leads the user turn.
fn format_phi3(prompt: &Prompt) -> String {
    format!(
        "<|user|>\n{}\n\n{}<|end|>\n<|assistant|>\n",
        prompt.system, prompt.user
    )
}

impl InferenceBackend for LlamaBackend {
    fn generate(&self, prompt: &Prompt, budget: usize) -> TokenStream {
        let (tx, rx) = mpsc::unbounded::<Result<String>>();
        let model = Arc::clone(&self.model);
        let gate = Arc::clone(&self.gate);
        let options = self.options;
        let text = format_phi3(prompt);
        let spawned = thread::Builder::new()
            .name("ember-llama".into())
            .spawn(move || {
                let _guard = gate.lock();
                if let Err(e) = run(&model, options, &text, budget, &tx) {
                    let _ = tx.unbounded_send(Err(e));
                }
            });
        if let Err(e) = spawned {
            return Box::pin(futures::stream::iter([Err(Error::Backend(e.to_string()))]));
        }
        Box::pin(rx)
    }
}

fn run(
    model: &LlamaModel,
    options: LlamaOptions,
    text: &str,
    budget: usize,
    tx: &mpsc::UnboundedSender<Result<String>>,
) -> Result<()> {
    let rt = runtime()?;
    let backend_err = |e: &dyn std::fmt::Display| Error::Backend(e.to_string());
    let vocab = model.vocab();
    let tokens = vocab.tokenize(text.as_bytes(), true, true);
    let budget_tokens = u32::try_from(budget).unwrap_or(u32::MAX);
    let n_prompt = u32::try_from(tokens.len()).unwrap_or(u32::MAX);
    if n_prompt.saturating_add(budget_tokens) > N_CTX {
        return Err(Error::Backend(TOO_LONG_MESSAGE.into()));
    }

    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(N_CTX))
        .with_n_batch(N_BATCH)
        .with_n_threads(options.threads)
        .with_n_threads_batch(options.threads);
    let mut ctx = model.new_context(rt, params).map_err(|e| backend_err(&e))?;

    // Decode the prompt in batches; only the last token needs logits.
    let mut batch = LlamaBatch::new(N_BATCH as usize, 1);
    let last = tokens.len() - 1;
    for (chunk_start, chunk) in tokens.chunks(N_BATCH as usize).enumerate() {
        batch.clear();
        for (j, &token) in chunk.iter().enumerate() {
            let i = chunk_start * N_BATCH as usize + j;
            let pos = i32::try_from(i).map_err(|e| backend_err(&e))?;
            batch
                .add(token, pos, &[0], i == last)
                .map_err(|e| backend_err(&e))?;
        }
        ctx.decode(&mut batch).map_err(|e| backend_err(&e))?;
    }

    let mut sampler = LlamaSampler::chain_simple([
        LlamaSampler::penalties(model.n_vocab(), 64, 1.1, 0.0, 0.0),
        LlamaSampler::top_k(40),
        LlamaSampler::top_p(0.9, 1),
        LlamaSampler::temp(0.3),
        LlamaSampler::dist(SEED),
    ]);

    let start = i32::try_from(tokens.len()).map_err(|e| backend_err(&e))?;
    let budget = i32::try_from(budget).map_err(|e| backend_err(&e))?;
    let mut pending = Vec::<u8>::new();
    for pos in start..start + budget {
        let token = sampler.sample(&ctx, batch.n_tokens() - 1);
        sampler.accept(token);
        if vocab.is_eog(token) {
            break;
        }
        pending.extend(vocab.token_to_piece(token, false, None));
        // Emit only whole UTF-8 characters; a multi-byte character can span tokens.
        let valid = match std::str::from_utf8(&pending) {
            Ok(_) => pending.len(),
            Err(e) => e.valid_up_to(),
        };
        if valid > 0 {
            let piece = String::from_utf8_lossy(&pending[..valid]).into_owned();
            pending.drain(..valid);
            if tx.unbounded_send(Ok(piece)).is_err() {
                return Ok(()); // the reader went away: stop generating
            }
        }
        batch.clear();
        batch
            .add(token, pos, &[0], true)
            .map_err(|e| backend_err(&e))?;
        ctx.decode(&mut batch).map_err(|e| backend_err(&e))?;
    }
    if !pending.is_empty() {
        let _ = tx.unbounded_send(Ok(String::from_utf8_lossy(&pending).into_owned()));
    }
    Ok(())
}
