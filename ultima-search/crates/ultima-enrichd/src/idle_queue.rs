//! Strict sequential idle queue enforcing the 8 GB RAM Rule:
//! NEVER loads two heavy AI models into RAM concurrently.

use std::collections::VecDeque;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrichmentStage {
    Classic,
    Tier1VisionOcrAsr,
    Tier2MultimodalVectors,
    Tier2DocSummary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrichmentJob {
    pub path: PathBuf,
    pub stage: EnrichmentStage,
}

#[derive(Debug, Clone, Copy)]
pub struct SystemPowerState {
    pub on_ac_power: bool,
    pub cpu_load_pct: f32,
    pub tier2_enabled: bool,
}

pub struct SequentialIdleQueue {
    classic_queue: VecDeque<PathBuf>,
    tier1_queue: VecDeque<PathBuf>,
    tier2_queue: VecDeque<EnrichmentJob>,
    active_heavy_stage: Option<EnrichmentStage>,
}

impl SequentialIdleQueue {
    pub fn new() -> Self {
        Self {
            classic_queue: VecDeque::new(),
            tier1_queue: VecDeque::new(),
            tier2_queue: VecDeque::new(),
            active_heavy_stage: None,
        }
    }

    pub fn enqueue_file(&mut self, path: PathBuf, allow_tier2: bool) {
        self.classic_queue.push_back(path.clone());
        self.tier1_queue.push_back(path.clone());
        if allow_tier2 {
            self.tier2_queue.push_back(EnrichmentJob {
                path: path.clone(),
                stage: EnrichmentStage::Tier2MultimodalVectors,
            });
            self.tier2_queue.push_back(EnrichmentJob {
                path,
                stage: EnrichmentStage::Tier2DocSummary,
            });
        }
    }

    /// Pop the next permissible job without ever overlapping two heavy model stages.
    pub fn pop_next(&mut self, power: SystemPowerState) -> Option<EnrichmentJob> {
        // Classic metadata is instant & synchronous; always runs first.
        if let Some(path) = self.classic_queue.pop_front() {
            return Some(EnrichmentJob {
                path,
                stage: EnrichmentStage::Classic,
            });
        }

        // Enforce strict single heavy model residency in RAM.
        if self.active_heavy_stage.is_some() {
            return None;
        }

        // Only run Tier 1 / Tier 2 when the host CPU is reasonably idle.
        if power.cpu_load_pct > 55.0 {
            return None;
        }

        if let Some(path) = self.tier1_queue.pop_front() {
            self.active_heavy_stage = Some(EnrichmentStage::Tier1VisionOcrAsr);
            return Some(EnrichmentJob {
                path,
                stage: EnrichmentStage::Tier1VisionOcrAsr,
            });
        }

        // Tier 2 (EmbeddingGemma 2 / rare LFM3-VL summaries) requires AC power + opt-in.
        if power.tier2_enabled && power.on_ac_power {
            if let Some(job) = self.tier2_queue.pop_front() {
                self.active_heavy_stage = Some(job.stage);
                return Some(job);
            }
        }

        None
    }

    pub fn mark_heavy_stage_finished(&mut self) {
        self.active_heavy_stage = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_runs_two_heavy_stages_concurrently_and_gates_tier2_on_ac_power() {
        let mut q = SequentialIdleQueue::new();
        q.enqueue_file(PathBuf::from("/tmp/doc.md"), true);

        let battery_idle = SystemPowerState {
            on_ac_power: false,
            cpu_load_pct: 10.0,
            tier2_enabled: true,
        };
        assert_eq!(q.pop_next(battery_idle).unwrap().stage, EnrichmentStage::Classic);
        assert_eq!(q.pop_next(battery_idle).unwrap().stage, EnrichmentStage::Tier1VisionOcrAsr);
        // While Tier 1 is active, no second heavy stage may start.
        assert!(q.pop_next(battery_idle).is_none());
        q.mark_heavy_stage_finished();
        // On battery, Tier 2 stays paused.
        assert!(q.pop_next(battery_idle).is_none());

        let ac_idle = SystemPowerState {
            on_ac_power: true,
            cpu_load_pct: 10.0,
            tier2_enabled: true,
        };
        assert_eq!(
            q.pop_next(ac_idle).unwrap().stage,
            EnrichmentStage::Tier2MultimodalVectors
        );
    }
}
