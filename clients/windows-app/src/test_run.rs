//! The setup's test: one dry run on the real screen, run in this app with
//! the Windows client's own backends. The brain plans and nothing acts.
//! Consent is the core gate's own question and consent file, the same as
//! the terminal client: the app only shows the question and passes on the
//! answer. Esc twice stops the run, as everywhere.

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use freefall_client_core::consent::{self, Gate};
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::{self, FAKE_TARGET, RunHooks};
use freefall_windows::win;

pub enum Event {
    /// A line of the run's output.
    Line(String),
    /// The consent question, word for word; the answer comes on the receiver.
    Ask(String),
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

/// A dry run of `text` against the brain at `url`. `answers`: the user's
/// answer to the consent question (true: accept). A closed channel is no
/// answer, so no screen is sent.
pub fn dry_run(
    url: &str,
    owner_token: Option<String>,
    text: &str,
    answers: Receiver<bool>,
    emit: Emit,
) -> Result<(), String> {
    let args: Vec<String> = ["--brain", url, "--mode", "dry-run", "--text", text]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let a = runner::parse_args(&args)?;
    if a.mode != Mode::DryRun {
        return Err("the setup's test is a dry run only".into());
    }
    win::init()?;
    let backends = win::backends(None, false)?;
    let monitor = win::monitor::Monitor::start()?;
    let ask_emit = emit.clone();
    let ask: consent::Ask = Box::new(move |question: &str| {
        ask_emit(Event::Ask(question.to_string()));
        // The gate reads an empty answer as yes and "n" as no.
        match answers.recv() {
            Ok(true) => Some(String::new()),
            Ok(false) => Some("n".into()),
            Err(_) => None,
        }
    });
    let hooks = RunHooks {
        target: FAKE_TARGET,
        user_events: Box::new(move || monitor.drain()),
        consent: Some(Gate::new(consent::default_path(), false, ask).sharing(sharing(&a))),
        owner_token,
    };
    runner::run_with_output(freefall_windows::CLIENT_NAME, &a, backends, hooks, move |line| {
        emit(Event::Line(line))
    })
}

/// The Windows client's own line about what is shared and how to stop,
/// without its advice for a terminal this app does not have.
fn sharing(a: &runner::Args) -> String {
    freefall_windows::disclosure(a).replace(", or close this terminal to stop", "")
}
