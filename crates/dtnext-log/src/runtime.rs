use crate::{
    config::invalid,
    record::{safe_value, Span},
    sink::{FileSink, Message},
    Color, Config, Console, Format, Level, Record,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fmt,
    io::{self, IsTerminal, Write},
    sync::{atomic::{AtomicBool, Ordering}, Arc},
};
use tracing::{field::{Field, Visit}, Event, Subscriber};
use tracing_subscriber::{
    filter::EnvFilter,
    fmt::{format::Writer, time::{FormatTime, SystemTime}},
    layer::{Context, SubscriberExt},
    registry::LookupSpan,
    util::SubscriberInitExt,
    Layer,
};

#[derive(Default, Clone)]
struct Fields(BTreeMap<String, Value>);
impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if self.0.len() < 64 { self.0.insert(field.name().into(), safe_value(field.name(), Value::String(value.into()))); }
    }
    fn record_i64(&mut self, field: &Field, value: i64) { self.number(field, value.into()); }
    fn record_u64(&mut self, field: &Field, value: u64) { self.number(field, value.into()); }
    fn record_bool(&mut self, field: &Field, value: bool) { self.number(field, Value::Bool(value)); }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.number(field, serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number));
    }
}
impl Fields {
    fn number(&mut self, field: &Field, value: Value) {
        if self.0.len() < 64 { self.0.insert(field.name().into(), safe_value(field.name(), value)); }
    }
}

struct EventLayer {
    component: String,
    format: Format,
    console: bool,
    color: bool,
    file: Option<std::sync::mpsc::SyncSender<Message>>,
    dropped: Arc<std::sync::atomic::AtomicU64>,
    active: Arc<AtomicBool>,
}

impl<S> Layer<S> for EventLayer where S: Subscriber + for<'a> LookupSpan<'a> {
    fn on_new_span(&self, attrs: &tracing::span::Attributes<'_>, id: &tracing::Id, cx: Context<'_, S>) {
        if let Some(span) = cx.span(id) {
            let mut fields = Fields::default();
            attrs.record(&mut fields);
            span.extensions_mut().insert(fields);
        }
    }
    fn on_record(&self, id: &tracing::Id, values: &tracing::span::Record<'_>, cx: Context<'_, S>) {
        if let Some(span) = cx.span(id) {
            if let Some(fields) = span.extensions_mut().get_mut::<Fields>() { values.record(fields); }
        }
    }
    fn on_event(&self, event: &Event<'_>, cx: Context<'_, S>) {
        if !self.active.load(Ordering::Acquire) { return; }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").map(|v| match v {
            Value::String(s) => s, other => other.to_string(),
        }).unwrap_or_default();
        let timestamp = timestamp();
        let level = match *event.metadata().level() {
            tracing::Level::ERROR => Level::Error, tracing::Level::WARN => Level::Warn,
            tracing::Level::INFO => Level::Info, tracing::Level::DEBUG => Level::Debug,
            tracing::Level::TRACE => Level::Trace,
        };
        let spans = cx.event_scope(event).map(|scope| scope.from_root().take(16).map(|span| {
            Span {
                name: crate::sanitize(span.name()),
                fields: span.extensions().get::<Fields>().map(|v| v.0.clone()).unwrap_or_default(),
            }
        }).collect()).unwrap_or_default();
        let mut record = Record { timestamp, level, component: self.component.clone(),
            target: crate::sanitize(event.metadata().target()), message, fields: fields.0, spans };
        let encode = |record: &Record| match self.format {
            Format::Text => record.text(),
            Format::Json => serde_json::to_string(record).unwrap_or_else(|_| "{\"level\":\"ERROR\",\"message\":\"log encoding failed\"}".into()),
        };
        let mut line = encode(&record);
        if line.len() > 32 * 1024 {
            record.fields.clear();
            record.fields.insert("truncated".into(), Value::Bool(true));
            record.spans.clear();
            line = encode(&record);
        }
        if self.console {
            let mut stderr = io::stderr().lock();
            if self.color {
                let color = match level { Level::Error => 31, Level::Warn => 33, Level::Info => 32, Level::Debug => 36, Level::Trace => 90 };
                let _ = writeln!(stderr, "\x1b[{color}m{line}\x1b[0m");
            } else { let _ = writeln!(stderr, "{line}"); }
        }
        if let Some(file) = &self.file {
            line.push('\n');
            if file.try_send(Message::Line(line.into_bytes())).is_err() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Own this until worker threads have stopped. Drop drains the accepted queue,
/// flushes and joins the writer. This is not a gameplay WAL or fsync guarantee.
pub struct Guard {
    file: Option<FileSink>,
    active: Arc<AtomicBool>,
}

impl Guard {
    pub fn flush(&self) -> io::Result<()> { self.file.as_ref().map_or(Ok(()), FileSink::flush) }
    pub fn dropped(&self) -> u64 {
        self.file.as_ref().map_or(0, |sink| sink.dropped.load(Ordering::Relaxed))
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        if let Some(file) = &self.file {
            if let Err(error) = file.flush() { eprintln!("ERROR dtnext-log: flush failed: {}", crate::sanitize(&error.to_string())); }
        }
        self.file.take();
    }
}

fn checked_filter(config: &Config) -> io::Result<EnvFilter> {
    config.validate()?;
    EnvFilter::try_new(&config.filter).map_err(|_| invalid("invalid log filter"))
}

/// Validate the effective settings without opening log files or installing a subscriber.
pub fn validate_config(config: Config) -> io::Result<()> {
    checked_filter(&config.with_env()?).map(drop)
}

pub fn init(config: Config, component: &str) -> io::Result<Guard> {
    let inherited_file = std::env::var_os("DTNEXT_LOG_FILE").is_some();
    let mut config = config.with_env()?;
    if inherited_file {
        // Environment is inherited by helper processes. Give each its own
        // rotating stream instead of sharing the parent's active file.
        if let Some(path) = &mut config.file {
            let component: String = component.chars().take(64)
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
            let mut name = path.as_os_str().to_owned();
            name.push(format!(".{component}.{}", std::process::id()));
            *path = name.into();
        }
    }
    let filter = checked_filter(&config)?;
    let file = config.file.as_deref().map(|path| FileSink::new(&config, path)).transpose()?;
    let active = Arc::new(AtomicBool::new(true));
    let layer = EventLayer {
        component: crate::sanitize(component), format: config.format,
        console: config.console == Console::Stderr,
        color: config.format == Format::Text && match config.ansi {
            Color::Auto => io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
            Color::Always => true, Color::Never => false,
        },
        file: file.as_ref().map(|sink| sink.sender.clone()),
        dropped: file.as_ref().map(|sink| sink.dropped.clone()).unwrap_or_default(),
        active: active.clone(),
    };
    tracing_subscriber::registry().with(filter).with(layer).try_init()
        .map_err(|_| io::Error::new(io::ErrorKind::AlreadyExists, "diagnostic logger already initialized"))?;
    Ok(Guard { file, active })
}

/// Diagnostics never go to stdout, preserving JSON and pipe protocols.
pub fn report_error(component: &str, error: &dyn fmt::Display) {
    eprintln!("ERROR {}: {}", crate::sanitize(component), crate::sanitize(&error.to_string()));
}

/// Standard CLI boundary: initialize once and redact failures before printing.
pub fn cli<E: fmt::Display>(component: &str, run: impl FnOnce() -> Result<(), E>) -> std::process::ExitCode {
    let guard = match init(Config::default(), component) {
        Ok(guard) => guard,
        Err(error) => { report_error(component, &error); return std::process::ExitCode::FAILURE; }
    };
    let result = match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = %crate::sanitize(&format!("{error:#}")), "command failed");
            std::process::ExitCode::FAILURE
        }
    };
    drop(guard);
    result
}
pub(crate) fn timestamp() -> String {
    let mut text = String::new();
    let _ = SystemTime.format_time(&mut Writer::new(&mut text));
    text
}
pub fn diagnostic(message: &str) {
    let message = crate::sanitize(message);
    match crate::level(&message) {
        Some(Level::Error) => tracing::error!("{message}"),
        Some(Level::Warn) => tracing::warn!("{message}"),
        Some(Level::Debug) => tracing::debug!("{message}"),
        Some(Level::Trace) => tracing::trace!("{message}"),
        _ => tracing::info!("{message}"),
    }
}