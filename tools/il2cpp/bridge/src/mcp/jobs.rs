use super::*;

pub(super) struct CallContext {
    pub(super) deadline: Instant,
    pub(super) cancelled: Arc<AtomicBool>,
}

impl CallContext {
    pub(super) fn new(timeout: Duration, cancelled: Arc<AtomicBool>) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            cancelled,
        }
    }
    pub(super) fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            bail!("Request cancelled; operations already started are not rolled back");
        }
        if Instant::now() >= self.deadline {
            bail!("MCP call deadline expired; operations already started are not rolled back");
        }
        Ok(())
    }
    pub(super) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
    fn io_timeout(&self) -> Duration {
        self.remaining()
            .min(Duration::from_millis(500))
            .max(Duration::from_millis(1))
    }
    pub(super) fn pause(&self, duration: Duration) -> Result<()> {
        let until = (Instant::now() + duration).min(self.deadline);
        while Instant::now() < until {
            self.check()?;
            thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(10)),
            );
        }
        self.check()
    }
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn client_token() -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "mcp:{}:{time:x}:{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    )
}

pub(super) fn native_request(
    transport: &dyn Transport,
    mut request: Value,
    context: &CallContext,
) -> Result<Value> {
    context.check()?;
    request["id"] = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed).into();
    transport.exchange(&request, context.io_timeout()).context("Native bridge exchange failed; a native operation already accepted may still complete. No automatic retry was attempted")
}

fn cancel_job(transport: &dyn Transport, token: &str) -> Option<Value> {
    transport
        .exchange(
            &json!({"op":"automation","name":"cancel","args":[{"clientToken":token}]}),
            Duration::from_millis(350),
        )
        .ok()
}

#[derive(Debug)]
pub(super) struct JobFailure(pub(super) Value);

impl fmt::Display for JobFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Automation {}: {}",
            self.0["state"].as_str().unwrap_or("failed"),
            self.0["error"]
                .as_str()
                .unwrap_or("operation did not complete")
        )
    }
}

impl std::error::Error for JobFailure {}

pub(super) fn call_automation(
    command: &str,
    parameters: Value,
    transport: &dyn Transport,
    context: &CallContext,
) -> Result<Value> {
    context.check()?;
    let token = client_token();
    let timeout = context.remaining().as_millis().clamp(1, 60000) as u64;
    let submitted = native_request(
        transport,
        json!({"op":"automation","name":"submit","args":[{"command":command,"params":parameters,"timeoutMs":timeout,"clientToken":token}]}),
        context,
    );
    let mut state = match submitted {
        Ok(value) => value,
        Err(err) => {
            let cancellation = cancel_job(transport, &token);
            return Err(anyhow!("Automation submission failed: {err:#}; cancellation status: {}. No automatic retry was attempted.",cancellation.unwrap_or_else(||json!({"state":"unknown","sideEffectsMayHaveOccurred":true}))));
        }
    };
    loop {
        if let Err(err) = context.check() {
            let mut cancellation = cancel_job(transport, &token).unwrap_or(state);
            cancellation["error"] = err.to_string().into();
            return Err(JobFailure(cancellation).into());
        }
        match state["state"].as_str() {
            Some("completed") => {
                return state
                    .get("result")
                    .cloned()
                    .context("Completed automation job has no structured result")
            }
            Some("error" | "cancelled" | "timed_out") => return Err(JobFailure(state).into()),
            Some("pending" | "running") => {}
            _ => {
                let _ = cancel_job(transport, &token);
                bail!("Bridge returned an invalid automation job state: {state}");
            }
        }
        if let Err(err) = context.pause(Duration::from_millis(35)) {
            let mut cancellation = cancel_job(transport, &token).unwrap_or(state);
            cancellation["error"] = err.to_string().into();
            return Err(JobFailure(cancellation).into());
        }
        state = match native_request(
            transport,
            json!({"op":"automation","name":"status","args":[{"clientToken":token}]}),
            context,
        ) {
            Ok(value) => value,
            Err(err) => {
                let cancellation = cancel_job(transport, &token);
                bail!(
                    "Automation status failed: {err:#}; cancellation status: {}",
                    cancellation.unwrap_or_else(
                        || json!({"state":"unknown","sideEffectsMayHaveOccurred":true})
                    )
                );
            }
        };
    }
}
