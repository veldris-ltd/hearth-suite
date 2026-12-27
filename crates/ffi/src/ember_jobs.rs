//! Streaming Ember generations through the JSON surface.
//!
//! The bindings are request/response, so streaming is a job the UI polls:
//! `ember_start` begins a generation and returns a job id, `ember_poll` returns
//! the text produced since the last poll (and the checked response once done),
//! and `ember_cancel` stops it. A native job drains the token stream on its
//! own thread; dropping the stream stops the backend at the next token. On
//! wasm32, which has no threads, the job runs to completion inside
//! `ember_start` and the first poll returns everything.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use hearth_ember_bridge::contract::{check_formula, parse_filter};
use hearth_ember_bridge::{Module, Task, TokenStream};

use crate::dto::{EmberPollDto, EmberResponse, FilterConditionDto, FilterSetDto};

/// At most this many jobs are kept; finished jobs nobody polls are dropped first.
const MAX_JOBS: usize = 16;

#[derive(Default)]
struct Job {
    unread: String,
    done: bool,
    response: Option<EmberResponse>,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
}

/// The live Ember jobs of one core.
#[derive(Default)]
pub(crate) struct Jobs {
    next: u32,
    table: Arc<Mutex<HashMap<u32, Job>>>,
}

/// What a finished job reports: the model name and whether it ran locally.
pub(crate) struct Meta {
    pub task: Task,
    pub module: Module,
    pub model: String,
    pub device_local: bool,
}

impl Jobs {
    /// Start draining `stream` as a new job and return its id.
    pub(crate) fn start(&mut self, stream: TokenStream, meta: Meta) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        let id = self.next;
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut table) = self.table.lock() {
            if table.len() >= MAX_JOBS {
                table.retain(|_, j| !j.done);
            }
            table.insert(
                id,
                Job {
                    cancel: Arc::clone(&cancel),
                    ..Job::default()
                },
            );
        }
        let table = Arc::clone(&self.table);
        let work = move || drain(&table, id, stream, &cancel, &meta);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Err(e) = std::thread::Builder::new()
                .name("ember-job".into())
                .spawn(work)
            {
                self.fail(id, &e.to_string());
            }
        }
        #[cfg(target_arch = "wasm32")]
        work();
        id
    }

    fn fail(&self, id: u32, error: &str) {
        if let Ok(mut table) = self.table.lock() {
            if let Some(job) = table.get_mut(&id) {
                job.error = Some(error.to_owned());
                job.done = true;
            }
        }
    }

    /// Text since the last poll; once done, the response, and the job is removed.
    pub(crate) fn poll(&self, id: u32) -> Option<EmberPollDto> {
        let mut table = self.table.lock().ok()?;
        let job = table.get_mut(&id)?;
        let out = EmberPollDto {
            delta: std::mem::take(&mut job.unread),
            done: job.done,
            response: job.response.clone(),
            error: job.error.clone(),
        };
        if job.done {
            table.remove(&id);
        }
        Some(out)
    }

    /// Ask a job to stop. Its next poll reports it done.
    pub(crate) fn cancel(&self, id: u32) {
        if let Ok(table) = self.table.lock() {
            if let Some(job) = table.get(&id) {
                job.cancel.store(true, Ordering::SeqCst);
            }
        }
    }
}

fn drain(
    table: &Mutex<HashMap<u32, Job>>,
    id: u32,
    mut stream: TokenStream,
    cancel: &AtomicBool,
    meta: &Meta,
) {
    let mut full = String::new();
    let mut error = None;
    futures::executor::block_on(async {
        while let Some(token) = stream.next().await {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            match token {
                Ok(piece) => {
                    full.push_str(&piece);
                    if let Ok(mut t) = table.lock() {
                        if let Some(job) = t.get_mut(&id) {
                            job.unread.push_str(&piece);
                        }
                    }
                }
                Err(e) => {
                    error = Some(e.to_string());
                    break;
                }
            }
        }
    });
    drop(stream); // stops the backend if we left early
    let response = error.is_none().then(|| finish(meta, &full));
    if let Ok(mut t) = table.lock() {
        if let Some(job) = t.get_mut(&id) {
            job.response = response;
            job.error = error;
            job.done = true;
        }
    }
}

/// Build the response, applying the output contract to Formula and Query.
pub(crate) fn finish(meta: &Meta, text: &str) -> EmberResponse {
    let mut response = EmberResponse {
        // Models often open with a space or newline (Phi-3 does); drop it.
        text: text.trim().to_owned(),
        model: meta.model.clone(),
        device_local: meta.device_local,
        rejected: None,
        filter: None,
    };
    match meta.task {
        Task::Query if meta.module != Module::Records => {}
        Task::Formula => match check_formula(&response.text) {
            Ok(line) => response.text = line,
            Err(r) => response.rejected = Some(r.message.to_owned()),
        },
        Task::Query => match parse_filter(&response.text) {
            Ok(filter) => {
                response.filter = Some(FilterSetDto {
                    matching: filter.matching.id().to_owned(),
                    conditions: filter
                        .conditions
                        .into_iter()
                        .map(|c| FilterConditionDto {
                            field: c.field,
                            op: c.op.to_owned(),
                            value: c.value,
                        })
                        .collect(),
                });
            }
            Err(r) => response.rejected = Some(r.message.to_owned()),
        },
        _ => {}
    }
    response
}
