//! The local message backend Ember uses whenever the bundled model is not
//! running: still loading, not installed, damaged, or too little memory
//! (P13.2, `AC-AI-7`, `AC-AI-12`). It replies with one calm, local sentence and
//! has no network path, so the offline-first guarantee holds on every path.

use futures::stream;
use hearth_ember_bridge::{InferenceBackend, Prompt, TokenStream};

/// Replies with a fixed message that explains why Ember cannot answer yet.
pub struct UnconfiguredBackend {
    message: String,
}

impl UnconfiguredBackend {
    /// While the model is being verified and loaded at start-up.
    pub fn loading() -> Self {
        Self::with_message(
            "Ember is getting ready on this device. Try again in a moment. \
             Nothing you write ever leaves this device.",
        )
    }

    /// A backend that explains `message` (for example the damaged-model text).
    pub fn with_message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl InferenceBackend for UnconfiguredBackend {
    fn generate(&self, _prompt: &Prompt, _budget: usize) -> TokenStream {
        Box::pin(stream::iter(vec![Ok(self.message.clone())]))
    }
}
