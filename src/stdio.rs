//! Stdout/stderr writes that tolerate a closed pipe.
//!
//! `println!` panics when the reader goes away (`pullhook … | head -1`). These macros stop writing to a stream once
//! it reports `BrokenPipe`, so the run finishes and the exit code still reflects the task results.

use std::fmt;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

static STDOUT_CLOSED: AtomicBool = AtomicBool::new(false);
static STDERR_CLOSED: AtomicBool = AtomicBool::new(false);

/// Write formatted text to stdout, ignoring a closed pipe.
pub fn write_stdout(args: fmt::Arguments<'_>) {
	write_to(&mut io::stdout().lock(), &STDOUT_CLOSED, args);
}

/// Write formatted text to stderr, ignoring a closed pipe.
pub fn write_stderr(args: fmt::Arguments<'_>) {
	write_to(&mut io::stderr().lock(), &STDERR_CLOSED, args);
}

fn write_to(stream: &mut impl Write, closed: &AtomicBool, args: fmt::Arguments<'_>) {
	if closed.load(Ordering::Relaxed) {
		return;
	}

	if let Err(error) = stream.write_fmt(args).and_then(|()| stream.flush())
		&& error.kind() == io::ErrorKind::BrokenPipe
	{
		closed.store(true, Ordering::Relaxed);
	}
}

/// `print!` that ignores a closed stdout.
macro_rules! out {
	($($arg:tt)*) => {
		$crate::stdio::write_stdout(format_args!($($arg)*))
	};
}

/// `println!` that ignores a closed stdout.
macro_rules! outln {
	() => {
		$crate::stdio::write_stdout(format_args!("\n"))
	};
	($($arg:tt)*) => {
		$crate::stdio::write_stdout(format_args!("{}\n", format_args!($($arg)*)))
	};
}

/// `eprint!` that ignores a closed stderr.
macro_rules! err {
	($($arg:tt)*) => {
		$crate::stdio::write_stderr(format_args!($($arg)*))
	};
}

/// `eprintln!` that ignores a closed stderr.
macro_rules! errln {
	() => {
		$crate::stdio::write_stderr(format_args!("\n"))
	};
	($($arg:tt)*) => {
		$crate::stdio::write_stderr(format_args!("{}\n", format_args!($($arg)*)))
	};
}

#[cfg(test)]
mod tests {
	use std::io::{self, Write};
	use std::sync::atomic::{AtomicBool, Ordering};

	use super::write_to;

	struct ClosedPipe {
		attempts: usize,
	}

	impl Write for ClosedPipe {
		fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
			self.attempts += 1;
			Err(io::Error::from(io::ErrorKind::BrokenPipe))
		}

		fn flush(&mut self) -> io::Result<()> {
			Ok(())
		}
	}

	#[test]
	fn broken_pipe_stops_further_writes_without_panicking() {
		let closed = AtomicBool::new(false);
		let mut pipe = ClosedPipe { attempts: 0 };

		write_to(&mut pipe, &closed, format_args!("first\n"));
		write_to(&mut pipe, &closed, format_args!("second\n"));

		assert!(closed.load(Ordering::Relaxed));
		assert_eq!(pipe.attempts, 1);
	}
}
