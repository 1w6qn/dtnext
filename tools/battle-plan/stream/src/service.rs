//! Bounded line protocol for long-lived planners. Only the caller knows how to
//! decode a game state or encode an event. Keep protocol logic out of Search.
use std::fmt;
use std::io::{self, BufRead, Read, Write};
use std::sync::{Mutex, MutexGuard};
use std::thread;

use crate::{Budget, Cursor, Search, Snapshot, Stream, SubmitError, Verified};

/// Number of payload bytes, excluding LF or CRLF. A longer line is drained
/// without buffering the remainder; the next line starts a fresh request.
pub const MAX_INPUT_BYTES: usize = 1 << 20;

#[derive(Debug)]
pub enum Command<I> {
    Submit {
        revision: u64,
        input: I,
        budget: Budget,
    },
    /// A structurally valid update ran out of time rebuilding the state.
    /// Accepted only after the budget's deadline or reserved cutoff.
    Expired {
        revision: u64,
        budget: Budget,
    },
    Cancel {
        revision: u64,
    },
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    TooLong,
    InvalidUtf8,
    Parse,
    Stale,
    CancelRejected,
    Closed,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLong => "line_too_long",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::Parse => "invalid_request",
            Self::Stale => "stale_revision",
            Self::CancelRejected => "cancel_rejected",
            Self::Closed => "stream_closed",
        }
    }
}

#[derive(Debug)]
pub enum Event<'a, P, S> {
    Accepted {
        revision: u64,
    },
    Snapshot(&'a Snapshot<P, S>),
    Error {
        line: u64,
        revision: Option<u64>,
        kind: ErrorKind,
        message: &'a str,
    },
    Quit,
}

/// Run a single line-oriented planning session. The input reader stays on
/// this thread. A separate observer publishes improvements even when the next
/// line has not arrived. Only a valid fresh Submit or Expired replaces the state.
/// EOF drains the final revision; Quit cancels immediately. A cancelled
/// revision is acknowledged by its terminal snapshot. Encode must return one
/// unframed line. Every event is flushed; slow output cannot stall search.
pub fn serve<I, P, S, D, E, F>(
    mut reader: impl BufRead,
    mut writer: impl Write + Send,
    build: impl FnMut(I, &Budget, Option<&Verified<P, S>>) -> D + Send + 'static,
    parse: impl FnMut(&str) -> Result<Command<I>, E>,
    mut encode: impl FnMut(Event<'_, P, S>) -> Result<String, F> + Send,
) -> io::Result<()>
where
    I: Send + 'static,
    P: Send + Sync + 'static,
    S: Ord + Send + Sync + 'static,
    D: Search<Plan = P, Score = S>,
    E: fmt::Display,
    F: fmt::Display,
{
    let stream = Stream::spawn_with_hint(build)?;
    let mut send = move |event: Event<'_, P, S>| {
        let mut line = encode(event).map_err(|e| io::Error::other(e.to_string()))?;
        if line.is_empty() || line.contains(['\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "encoder must return a single unframed line",
            ));
        }
        line.push('\n');
        writer.write_all(line.as_bytes())?;
        writer.flush()
    };
    let output = Mutex::new(Output {
        send: &mut send,
        last: None,
        failed: false,
    });
    thread::scope(|scope| {
        let observer = thread::Builder::new()
            .name("dtnext-plan-output".into())
            .spawn_scoped(scope, || {
                let _guard = CloseOnExit(&stream);
                let mut cursor = None;
                while let Some(snapshot) = stream.wait(cursor, None) {
                    cursor = Some(snapshot.cursor);
                    if snapshot.best.is_none() && snapshot.stop.is_none() {
                        continue;
                    }
                    let mut out = lock(&output)?;
                    // An update may have arrived while waiting for a slow writer.
                    if stream
                        .snapshot()
                        .is_some_and(|now| now.cursor == snapshot.cursor)
                    {
                        out.snapshot(&snapshot)?;
                    }
                }
                io::Result::Ok(())
            })?;
        let read = {
            let _guard = CloseOnExit(&stream);
            read_commands(&stream, &mut reader, parse, &output)
        };
        observer
            .join()
            .map_err(|_| io::Error::other("planner output thread panicked"))??;
        read
    })
}

struct CloseOnExit<'a, I, P, S>(&'a Stream<I, P, S>);

impl<I, P, S> Drop for CloseOnExit<'_, I, P, S> {
    fn drop(&mut self) {
        self.0.close();
    }
}

type SendLine<'a, P, S> = dyn FnMut(Event<'_, P, S>) -> io::Result<()> + Send + 'a;

struct Output<'a, P, S> {
    send: &'a mut SendLine<'a, P, S>,
    last: Option<Cursor>,
    failed: bool,
}

fn lock<'a, T>(mutex: &'a Mutex<T>) -> io::Result<MutexGuard<'a, T>> {
    mutex
        .lock()
        .map_err(|_| io::Error::other("planner output failed"))
}

impl<P, S> Output<'_, P, S> {
    fn emit(&mut self, event: Event<'_, P, S>) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "planner output already failed",
            ));
        }
        self.failed = true;
        (self.send)(event)?;
        self.failed = false;
        Ok(())
    }

    fn snapshot(&mut self, snapshot: &Snapshot<P, S>) -> io::Result<()> {
        if self.last != Some(snapshot.cursor) {
            self.emit(Event::Snapshot(snapshot))?;
            self.last = Some(snapshot.cursor);
        }
        Ok(())
    }

    fn error(
        &mut self,
        line: u64,
        revision: Option<u64>,
        kind: ErrorKind,
        message: &str,
    ) -> io::Result<()> {
        self.emit(Event::Error {
            line,
            revision,
            kind,
            message,
        })
    }
}

fn read_commands<I, P, S, E: fmt::Display>(
    stream: &Stream<I, P, S>,
    reader: &mut impl BufRead,
    mut parse: impl FnMut(&str) -> Result<Command<I>, E>,
    output: &Mutex<Output<'_, P, S>>,
) -> io::Result<()> {
    let mut raw = Vec::new();
    let mut line = 0;
    let mut submitted = false;
    loop {
        raw.clear();
        if reader
            .by_ref()
            .take(MAX_INPUT_BYTES as u64 + 2)
            .read_until(b'\n', &mut raw)?
            == 0
        {
            break;
        }
        line += 1;
        if raw.last() == Some(&b'\n') {
            raw.pop();
            if raw.last() == Some(&b'\r') {
                raw.pop();
            }
        } else if raw.len() > MAX_INPUT_BYTES {
            reader.skip_until(b'\n')?;
        }
        if raw.len() > MAX_INPUT_BYTES {
            lock(output)?.error(line, None, ErrorKind::TooLong, "input exceeds 1 MiB")?;
            continue;
        }
        let Ok(text) = std::str::from_utf8(&raw) else {
            lock(output)?.error(
                line,
                None,
                ErrorKind::InvalidUtf8,
                "input is not valid UTF-8",
            )?;
            continue;
        };
        let command = match parse(text) {
            Ok(command) => command,
            Err(error) => {
                lock(output)?.error(line, None, ErrorKind::Parse, &error.to_string())?;
                continue;
            }
        };

        // Serialize acknowledgements with the observer. No snapshot can
        // precede its acknowledgement or follow a newer acknowledgement.
        let mut out = lock(output)?;
        let (revision, input, budget) = match command {
            Command::Submit {
                revision,
                input,
                budget,
            } => (revision, Some(input), budget),
            Command::Expired { revision, budget } => {
                if budget.stop_reason() != Some(crate::Stop::Deadline) {
                    out.error(
                        line,
                        Some(revision),
                        ErrorKind::Parse,
                        "expired update requires an elapsed computation cutoff",
                    )?;
                    continue;
                }
                (revision, None, budget)
            }
            Command::Cancel { revision } => {
                if stream.cancel(revision) {
                    let snapshot = stream
                        .snapshot()
                        .ok_or_else(|| io::Error::other("planner worker closed"))?;
                    out.snapshot(&snapshot)?;
                } else {
                    out.error(
                        line,
                        Some(revision),
                        ErrorKind::CancelRejected,
                        "revision is not current or already cancelled",
                    )?;
                }
                continue;
            }
            Command::Quit => {
                stream.close();
                return out.emit(Event::Quit);
            }
        };
        match stream.replace(revision, input, budget) {
            Ok(()) => {
                submitted = true;
                out.emit(Event::Accepted { revision })?;
            }
            Err(e @ SubmitError::Stale { .. }) => {
                out.error(line, Some(revision), ErrorKind::Stale, &e.to_string())?;
            }
            Err(SubmitError::Closed) => {
                out.error(
                    line,
                    Some(revision),
                    ErrorKind::Closed,
                    "planner worker closed",
                )?;
                return Err(io::Error::other("planner worker closed"));
            }
        }
    }
    if submitted {
        let mut cursor = None;
        loop {
            let snapshot = stream
                .wait(cursor, None)
                .ok_or_else(|| io::Error::other("planner worker closed"))?;
            if snapshot.stop.is_some() {
                lock(output)?.snapshot(&snapshot)?;
                break;
            }
            cursor = Some(snapshot.cursor);
        }
    }
    Ok(())
}
