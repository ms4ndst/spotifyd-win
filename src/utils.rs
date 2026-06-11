use std::time::Duration;

/// Exponential backoff with base 2.
pub(crate) struct Backoff {
    retry_counter: u8,
    max_retries: u8,
    initial_backoff: Duration,
}

impl Backoff {
    pub(crate) fn new(max_retries: u8, initial_backoff: Duration) -> Self {
        Self { retry_counter: 0, max_retries, initial_backoff }
    }

    pub(crate) fn next_backoff(&mut self) -> Result<Duration, ()> {
        if self.retry_counter >= self.max_retries {
            return Err(());
        }
        let d = self.initial_backoff * 2u32.pow(self.retry_counter as u32);
        self.retry_counter += 1;
        Ok(d)
    }

    pub(crate) fn retries(&self) -> u8 { self.retry_counter }
    pub(crate) fn max_retries(&self) -> u8 { self.max_retries }
}

impl Default for Backoff {
    fn default() -> Self { Self::new(4, Duration::from_secs(5)) }
}
