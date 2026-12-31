//! Stateful cleaning session supporting step-by-step (`Reclean`) and automatic
//! multi-pass (`Auto Clean`) workflows with progress callbacks.

use crate::clean_worker::HashCleanWorker;
use crate::types::{CleanProgress, CleanReport, CleaningConfig, Polyline2, ProgressTone};

/// Per-tab stateful session wrapping [`HashCleanWorker`].
#[derive(Clone, Debug)]
pub struct CleaningSession {
    polylines: Vec<Polyline2>,
    config: CleaningConfig,
    last_report: Option<CleanReport>,
    iteration: usize,
}

impl CleaningSession {
    pub fn new(polylines: Vec<Polyline2>, config: CleaningConfig) -> Self {
        Self { polylines, config: config.sanitized(), last_report: None, iteration: 0 }
    }

    pub fn polylines(&self) -> &[Polyline2] {
        &self.polylines
    }

    pub fn into_polylines(self) -> Vec<Polyline2> {
        self.polylines
    }

    pub fn config(&self) -> &CleaningConfig {
        &self.config
    }

    pub fn iteration(&self) -> usize {
        self.iteration
    }

    pub fn last_report(&self) -> Option<&CleanReport> {
        self.last_report.as_ref()
    }

    /// Run Step 0 analysis without mutating geometry.
    pub fn analyze(&mut self) -> CleanReport {
        let mut report = HashCleanWorker::analyze(&self.polylines, &self.config);
        report.iterations_run = self.iteration;
        self.last_report = Some(report.clone());
        report
    }

    /// Execute one manual cleaning cycle (`Reclean`), then re-analyze.
    pub fn step_clean(&mut self) -> (CleanReport, usize) {
        let (next, changes) = HashCleanWorker::clean_once(std::mem::take(&mut self.polylines), &self.config);
        self.polylines = next;
        self.iteration = self.iteration.saturating_add(1);
        let mut report = HashCleanWorker::analyze(&self.polylines, &self.config);
        report.iterations_run = self.iteration;
        report.converged = report.summary.is_clean() || changes == 0;
        report.progress = CleanProgress {
            percent: 100,
            iteration: self.iteration,
            stage: if report.summary.is_clean() {
                format!("Step {} — clean (0 errors)", self.iteration)
            } else {
                format!("Step {} — {} fix(es), {} remaining", self.iteration, changes, report.summary.total())
            },
            remaining_errors: report.summary.total(),
            tone: if report.summary.is_clean() { ProgressTone::CleanSuccess } else { ProgressTone::RemainingWarnings },
        };
        self.last_report = Some(report.clone());
        (report, changes)
    }

    /// Run iterative automatic cleaning until 0 errors remain, no further changes occur,
    /// or `config.max_iterations` is reached.
    pub fn clean_automatically(&mut self) -> CleanReport {
        self.clean_automatically_with_progress(|_| {})
    }

    /// Run automatic cleaning while emitting [`CleanProgress`] snapshots to `on_progress`.
    pub fn clean_automatically_with_progress<F: FnMut(CleanProgress)>(&mut self, mut on_progress: F) -> CleanReport {
        let max_iter = self.config.max_iterations.max(1);
        let initial = HashCleanWorker::analyze(&self.polylines, &self.config);
        let initial_errors = initial.summary.total();

        on_progress(CleanProgress {
            percent: 0,
            iteration: self.iteration,
            stage: format!("Starting auto clean ({initial_errors} error(s))"),
            remaining_errors: initial_errors,
            tone: ProgressTone::Running,
        });

        let mut report = initial;
        if initial_errors > 0 {
            for step in 1..=max_iter {
                let (next, changes) = HashCleanWorker::clean_once(std::mem::take(&mut self.polylines), &self.config);
                self.polylines = next;
                self.iteration = self.iteration.saturating_add(1);
                report = HashCleanWorker::analyze(&self.polylines, &self.config);
                let remaining = report.summary.total();
                let pct = ((step * 95) / max_iter).min(95) as u8;

                on_progress(CleanProgress {
                    percent: pct,
                    iteration: self.iteration,
                    stage: format!("Pass {step}/{max_iter} — {remaining} remaining"),
                    remaining_errors: remaining,
                    tone: ProgressTone::Running,
                });

                if remaining == 0 || changes == 0 {
                    break;
                }
            }
        }

        let remaining = report.summary.total();
        let tone = if remaining == 0 { ProgressTone::CleanSuccess } else { ProgressTone::RemainingWarnings };
        let stage = if remaining == 0 {
            format!("Auto clean complete — 0 errors ({} pass(es))", self.iteration)
        } else {
            format!("Auto clean finished — {remaining} warning(s) remaining ({} pass(es))", self.iteration)
        };
        let progress = CleanProgress { percent: 100, iteration: self.iteration, stage, remaining_errors: remaining, tone };
        on_progress(progress.clone());

        report.iterations_run = self.iteration;
        report.converged = remaining == 0;
        report.progress = progress;
        self.last_report = Some(report.clone());
        report
    }
}
