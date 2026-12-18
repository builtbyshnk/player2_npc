//! Owner-scoped, single-flight execution. Only a completed foreground job
//! can advance a waiting run. Provider responses are correlated by Pending.
use crate::protocol::Intent;
use std::time::{Duration, Instant};

const LIMIT: usize = 24;
const LIFETIME: Duration = Duration::from_secs(600);

pub struct Run {
    pub goal: String,
    deadline: Instant,
    steps: usize,
    waiting: Option<Intent>,
    last: Option<(Intent, String)>,
    repeats: usize,
    trace: Vec<String>,
}

impl Run {
    pub fn new(goal: String, now: Instant) -> Self {
        Self {
            goal,
            deadline: now + LIFETIME,
            steps: 0,
            waiting: None,
            last: None,
            repeats: 0,
            trace: vec![],
        }
    }
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }
    pub fn stop_reason(&self, now: Instant) -> Option<&'static str> {
        if now >= self.deadline {
            Some("Goal timed out after ten minutes.")
        } else if self.waiting() {
            None
        } else if self.repeats >= 2 {
            Some("Goal paused after three identical actions and results. Please check my progress.")
        } else if self.steps >= LIMIT {
            Some("Stopped at the 24-action goal limit.")
        } else {
            None
        }
    }
    pub fn start(&mut self, intent: Intent) {
        self.steps += 1;
        self.waiting = Some(intent);
    }
    pub fn complete(&mut self, result: &str) {
        let Some(action) = self.waiting.take() else {
            return;
        };
        let entry = (action, result.to_string());
        self.repeats = if self.last.as_ref() == Some(&entry) {
            self.repeats + 1
        } else {
            0
        };
        let label = format!("{:?}", entry.0);
        self.trace.push(format!("{label} -> {result}"));
        self.last = Some(entry);
    }
    pub fn prompt(&self) -> String {
        let mut text = format!(
            "Goal step {} of {LIMIT}. Latest results first: ",
            self.steps + 1
        );
        for line in self.trace.iter().rev() {
            for c in line.chars().chain([' ']) {
                if text.len() + c.len_utf8() > crate::protocol::MAX_PROMPT {
                    return text;
                }
                text.push(if c.is_control() { ' ' } else { c });
            }
        }
        text
    }
}

pub fn compound(text: &str) -> bool {
    [" then ", " and ", ";", ", "]
        .iter()
        .any(|separator| text.contains(separator))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn job_completion_advances_once_and_bounds_trace() {
        let now = Instant::now();
        let mut run = Run::new("mine then craft".into(), now);
        run.start(Intent::Inventory {});
        assert!(run.waiting());
        run.complete("oak_log x4");
        run.complete("silent job");
        assert!(!run.waiting());
        assert!(run.prompt().contains("oak_log x4"));
        assert!(!run.prompt().contains("silent"));
        run.start(Intent::Craftable {});
        run.complete(&"🌲".repeat(512));
        assert!(crate::protocol::valid_text(&run.prompt(), 512));
        assert!(run.stop_reason(now + LIFETIME).is_some());
    }
    #[test]
    fn repeated_results_and_action_budget_stop_runs() {
        let now = Instant::now();
        let mut run = Run::new("test".into(), now);
        for _ in 0..3 {
            run.start(Intent::Status {});
            run.complete("same");
        }
        assert!(run.stop_reason(now).is_some());
        let mut run = Run::new("test".into(), now);
        for i in 0..LIMIT {
            assert!(run.stop_reason(now).is_none());
            run.start(Intent::Status {});
            run.complete(&i.to_string());
        }
        assert!(run.stop_reason(now).is_some());
    }
}
