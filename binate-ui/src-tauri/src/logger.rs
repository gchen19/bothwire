use chrono::Utc;
use std::fs::File;
use std::io::Write;

/// Maximum line buffer size before forcing a flush in timestamped mode.
/// Prevents unbounded memory growth when logging binary data or very long lines.
const MAX_LINE_BUFFER_SIZE: usize = 16_384; // 16 KB

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LogFormat {
    Raw,
    Timestamped,
}

pub struct SessionLogger {
    file: Option<File>,
    format: LogFormat,
    line_buffer: Vec<u8>,
    file_path: String,
}

impl Default for SessionLogger {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionLogger {
    pub fn new() -> Self {
        Self {
            file: None,
            format: LogFormat::Raw,
            line_buffer: Vec::new(),
            file_path: String::new(),
        }
    }

    /// Start logging to the given path with the specified format.
    pub fn start(&mut self, path: &str, format: LogFormat) -> Result<(), String> {
        let file = File::create(path).map_err(|e| format!("Failed to create log file: {}", e))?;
        self.file = Some(file);
        self.format = format;
        self.file_path = path.to_string();
        self.line_buffer.clear();

        if format == LogFormat::Timestamped {
            let header = format!(
                "--- Session log started at {} ---\n",
                Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            );
            if let Some(ref mut f) = self.file {
                f.write_all(header.as_bytes())
                    .map_err(|e| format!("Failed to write header: {}", e))?;
            }
        }

        Ok(())
    }

    /// Write data to the log.
    pub fn log(&mut self, data: &[u8]) {
        if self.file.is_none() {
            return;
        }

        match self.format {
            LogFormat::Raw => {
                if let Some(ref mut f) = self.file {
                    let _ = f.write_all(data);
                }
            }
            LogFormat::Timestamped => {
                self.line_buffer.extend_from_slice(data);

                // Process complete lines
                while let Some(newline_pos) = self.line_buffer.iter().position(|&b| b == b'\n') {
                    let line_data: Vec<u8> = self.line_buffer.drain(..=newline_pos).collect();
                    let timestamp = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    let prefix = format!("[{}] ", timestamp);
                    if let Some(ref mut f) = self.file {
                        let _ = f.write_all(prefix.as_bytes());
                        let _ = f.write_all(&line_data);
                    }
                }

                // Safety flush at 16KB
                if self.line_buffer.len() >= MAX_LINE_BUFFER_SIZE {
                    self.flush_buffer();
                }
            }
        }
    }

    /// Stop logging, flush remaining buffer, write footer if timestamped, close file.
    pub fn stop(&mut self) {
        if self.file.is_none() {
            return;
        }

        if self.format == LogFormat::Timestamped {
            // Flush remaining buffer
            if !self.line_buffer.is_empty() {
                let timestamp = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let prefix = format!("[{}] ", timestamp);
                if let Some(ref mut f) = self.file {
                    let _ = f.write_all(prefix.as_bytes());
                    let _ = f.write_all(&self.line_buffer);
                    let _ = f.write_all(b"\n");
                }
                self.line_buffer.clear();
            }

            let footer = format!(
                "--- Session log ended at {} ---\n",
                Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            );
            if let Some(ref mut f) = self.file {
                let _ = f.write_all(footer.as_bytes());
            }
        }

        self.file = None;
        self.file_path.clear();
    }

    /// Check if logging is active.
    pub fn is_active(&self) -> bool {
        self.file.is_some()
    }

    /// Get the current log file path, if active.
    pub fn path(&self) -> Option<&str> {
        if self.is_active() {
            Some(&self.file_path)
        } else {
            None
        }
    }

    /// Force flush any buffered data (for timestamped mode safety flush).
    pub fn flush(&mut self) {
        if self.format == LogFormat::Timestamped && !self.line_buffer.is_empty() {
            self.flush_buffer();
        }
    }

    fn flush_buffer(&mut self) {
        let timestamp = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let prefix = format!("[{}] ", timestamp);
        if let Some(ref mut f) = self.file {
            let _ = f.write_all(prefix.as_bytes());
            let _ = f.write_all(&self.line_buffer);
            let _ = f.write_all(b"\n");
        }
        self.line_buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Returns the temp dir guard alongside the log path inside it. Bind the
    /// guard for the whole test: dropping it removes the directory, including
    /// when a failing assert unwinds past any explicit cleanup.
    fn tmp_path(name: &str) -> (TempDir, String) {
        let dir = tempfile::Builder::new()
            .prefix("binate-logger-test-")
            .tempdir()
            .unwrap();
        let path = dir.path().join(name).to_string_lossy().to_string();
        (dir, path)
    }

    #[test]
    fn test_raw_logging() {
        let (_tmp, path) = tmp_path("raw.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Raw).unwrap();
        logger.log(b"Hello, World!");
        logger.stop();

        let contents = fs::read(&path).unwrap();
        assert_eq!(contents, b"Hello, World!");
    }

    #[test]
    fn test_raw_logging_multiple_writes() {
        let (_tmp, path) = tmp_path("raw_multi.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Raw).unwrap();
        logger.log(b"Hello");
        logger.log(b", World!");
        logger.stop();

        let contents = fs::read_to_string(&path).unwrap();
        assert_eq!(contents, "Hello, World!");
    }

    #[test]
    fn test_timestamped_logging() {
        let (_tmp, path) = tmp_path("ts.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();
        logger.log(b"test line\n");
        logger.stop();

        let contents = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = contents.lines().collect();
        // Header, timestamped line, footer = at least 3 lines
        assert!(
            lines.len() >= 3,
            "Expected at least 3 lines, got {}",
            lines.len()
        );
        // Data line should have a timestamp prefix
        assert!(
            lines[1].starts_with('['),
            "Line should start with timestamp bracket"
        );
        assert!(
            lines[1].contains("test line"),
            "Line should contain 'test line'"
        );
    }

    #[test]
    fn test_timestamped_buffering() {
        let (_tmp, path) = tmp_path("ts_buf.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();
        logger.log(b"partial");

        // Read file — should only contain header, data should be buffered
        let mid = fs::read_to_string(&path).unwrap();
        assert!(!mid.contains("partial"), "Partial line should be buffered");

        // Now send newline
        logger.log(b"\n");
        logger.stop();

        let contents = fs::read_to_string(&path).unwrap();
        assert!(
            contents.contains("partial"),
            "Flushed data should contain 'partial'"
        );
    }

    #[test]
    fn test_safety_flush() {
        let (_tmp, path) = tmp_path("safety.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();

        // Write exactly MAX_LINE_BUFFER_SIZE bytes without a newline
        let big_chunk = vec![0x41u8; MAX_LINE_BUFFER_SIZE];
        logger.log(&big_chunk);

        // The buffer should have been flushed (safety flush triggered)
        let mid_contents = fs::read(&path).unwrap();
        assert!(
            mid_contents.len() > MAX_LINE_BUFFER_SIZE / 2,
            "Safety flush should have written the large buffer"
        );

        logger.stop();
    }

    #[test]
    fn test_data_under_safety_limit_stays_buffered() {
        let (_tmp, path) = tmp_path("under.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();

        let chunk = vec![0x41u8; MAX_LINE_BUFFER_SIZE - 1];
        logger.log(&chunk);

        // Read file — should only contain header
        let mid = fs::read_to_string(&path).unwrap();
        let header_lines: Vec<&str> = mid.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(
            header_lines.len(),
            1,
            "Only header should be written; data stays buffered"
        );

        logger.stop();

        // After stop, buffer should be flushed
        let final_contents = fs::read(&path).unwrap();
        assert!(
            final_contents.len() > MAX_LINE_BUFFER_SIZE / 2,
            "stop() should flush the buffered data"
        );
    }

    #[test]
    fn test_start_stop_lifecycle() {
        let (_tmp, path) = tmp_path("lifecycle.log");
        let mut logger = SessionLogger::new();

        assert!(!logger.is_active());
        logger.start(&path, LogFormat::Raw).unwrap();
        assert!(logger.is_active());
        logger.stop();
        assert!(!logger.is_active());
    }

    #[test]
    fn test_header_footer() {
        let (_tmp, path) = tmp_path("hf.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();
        logger.stop();

        let contents = fs::read_to_string(&path).unwrap();
        assert!(
            contents.contains("--- Session log started at"),
            "Should contain header"
        );
        assert!(
            contents.contains("--- Session log ended at"),
            "Should contain footer"
        );
    }

    #[test]
    fn test_log_inactive() {
        let mut logger = SessionLogger::new();
        // Logging when not started should be a no-op (no panic)
        logger.log(b"this should not crash");
        assert!(!logger.is_active());
    }

    #[test]
    fn test_double_stop() {
        let (_tmp, path) = tmp_path("double.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();
        logger.log(b"data\n");
        logger.stop();
        logger.stop(); // should not panic
        assert!(!logger.is_active());
    }

    #[test]
    fn test_timestamped_multiple_newlines() {
        let (_tmp, path) = tmp_path("multi_nl.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();
        logger.log(b"line1\nline2\nline3\n");
        logger.stop();

        let contents = fs::read_to_string(&path).unwrap();
        let bracket_lines: Vec<&str> = contents.lines().filter(|l| l.starts_with('[')).collect();
        assert_eq!(
            bracket_lines.len(),
            3,
            "Should have 3 timestamped data lines"
        );
    }

    #[test]
    fn test_stop_flushes_buffer() {
        let (_tmp, path) = tmp_path("flush_stop.log");
        let mut logger = SessionLogger::new();
        logger.start(&path, LogFormat::Timestamped).unwrap();
        logger.log(b"unflushed data");
        logger.stop();

        let contents = fs::read_to_string(&path).unwrap();
        assert!(
            contents.contains("unflushed data"),
            "stop() should flush remaining buffer"
        );
        assert!(contents.contains("--- Session log ended at"));
    }
}
