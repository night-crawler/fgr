use std::io::{self, LineWriter, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ignore::{DirEntry, WalkParallel, WalkState};
use kanal::{ReceiveErrorTimeout, Receiver, Sender};

use crate::evaluate::execution_manager::ExecutionManager;
use crate::{Evaluate as _, GenericError};

enum EntryMessage {
    Success(DirEntry),
    Error(DirEntry, GenericError),
}

fn walk_entries(
    walk: WalkParallel,
    plan: &ExecutionManager,
    sender: &Sender<EntryMessage>,
    stopped: &AtomicBool,
) {
    walk.run(|| {
        Box::new(move |entry| {
            if stopped.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }

            let Ok(entry) = entry else {
                return WalkState::Continue;
            };

            let eval_result = plan.evaluate(&entry);

            let message = match eval_result {
                Ok(matched) if matched => EntryMessage::Success(entry),
                Err(error) => match &error {
                    GenericError::IoError(io_error)
                        if io_error.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        EntryMessage::Error(entry, error)
                    }
                    _ => return WalkState::Continue,
                },
                _ => return WalkState::Continue,
            };

            if sender.send(message).is_err() {
                // The output loop has already stopped.
                return WalkState::Quit;
            }

            WalkState::Continue
        })
    })
}

fn receive_entries(
    receiver: &Receiver<EntryMessage>,
    stopped: &AtomicBool,
    separator: u8,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<()> {
    while !stopped.load(Ordering::Relaxed) {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(EntryMessage::Success(entry)) => {
                stdout.write_all(entry.path().as_os_str().as_bytes())?;
                stdout.write_all(&[separator])?;
            }
            Ok(EntryMessage::Error(entry, error)) => {
                stderr.write_all(entry.path().as_os_str().as_bytes())?;
                writeln!(stderr, "\n\t{error:?}")?;
            }
            Err(ReceiveErrorTimeout::Timeout) => {
                stdout.flush()?;
                stderr.flush()?;
            }
            // Dropping the last sender also wakes a waiting receiver with Closed.
            Err(ReceiveErrorTimeout::SendClosed | ReceiveErrorTimeout::Closed) => break,
        }
    }
    let stdout_result = stdout.flush();
    let stderr_result = stderr.flush();
    stdout_result.and(stderr_result)
}

pub fn search(
    walk: WalkParallel,
    plan: ExecutionManager,
    print0: bool,
) -> io::Result<ExitCode> {
    let stopped = Arc::new(AtomicBool::new(false));
    let signal_stop = Arc::clone(&stopped);
    let mut interrupted = false;
    ctrlc::set_handler(move || {
        if interrupted {
            std::process::exit(130);
        }
        interrupted = true;
        signal_stop.store(true, Ordering::Relaxed);
    })
    .map_err(io::Error::other)?;

    let (sender, receiver) = kanal::unbounded();
    let walk_stop = Arc::clone(&stopped);
    let walker = std::thread::Builder::new()
        .spawn(move || walk_entries(walk, &plan, &sender, &walk_stop))?;

    let separator = if print0 { b'\0' } else { b'\n' };
    let output = receive_entries(
        &receiver,
        &stopped,
        separator,
        &mut LineWriter::with_capacity(10 * 1024, io::stdout().lock()),
        &mut io::stderr(),
    );
    if output.is_err() {
        stopped.store(true, Ordering::Relaxed);
    }
    drop(receiver);
    let traversal =
        walker.join().map_err(|_| io::Error::other("file traversal thread panicked"));
    output?;
    traversal?;
    Ok(if stopped.load(Ordering::Relaxed) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_flush_errors_are_reported() -> io::Result<()> {
        let (sender, receiver) = kanal::unbounded();
        drop(sender);
        let mut backing = [];
        let mut output = io::BufWriter::new(&mut backing[..]);
        output.write_all(b"path\0")?;
        let error = receive_entries(
            &receiver,
            &AtomicBool::new(false),
            b'\0',
            &mut output,
            &mut io::sink(),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        Ok(())
    }
}
