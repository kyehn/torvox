//! OSC 9;4 进度上报的最近值锁存：每个会话只保留最新一条，消费后清除。
//!
//! 进度是持久状态而非事件流：上游回调在 VT 写入路径上同步执行，不得阻塞；
//! 锁存最新一条后由宿主每帧 `take()`，旧值被新值覆盖，UI 不会回放历史进度。

use parking_lot::Mutex;

use super::ProgressUpdate;

#[derive(Default)]
pub(crate) struct ProgressReportState {
    pending: Mutex<Option<ProgressUpdate>>,
}

impl ProgressReportState {
    pub(super) fn record(&self, update: ProgressUpdate) {
        *self.pending.lock() = Some(update);
    }

    pub(super) fn take(&self) -> Option<ProgressUpdate> {
        self.pending.lock().take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::ghostty_terminal::ProgressState;

    #[test]
    fn keeps_only_the_latest_update() {
        let state = ProgressReportState::default();
        state.record(ProgressUpdate {
            state: ProgressState::Set,
            progress: Some(10),
        });
        state.record(ProgressUpdate {
            state: ProgressState::Pause,
            progress: None,
        });
        assert_eq!(
            state.take(),
            Some(ProgressUpdate {
                state: ProgressState::Pause,
                progress: None,
            })
        );
        assert_eq!(state.take(), None);
    }
}
