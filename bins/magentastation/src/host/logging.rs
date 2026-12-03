use tetra_station::bootstrap::LoggingConfig;

pub fn initialize(config: &LoggingConfig, filename: &str) -> Result<tracing_appender::non_blocking::WorkerGuard, String> {
    let mut filter = tracing_subscriber::EnvFilter::try_new(&config.filter).map_err(|_| "invalid host logging filter")?;
    if config.filter.trim() == "info" {
        filter = filter.add_directive(
            "tetra_entities::messagerouter=warn"
                .parse()
                .map_err(|_| "invalid internal log directive")?,
        );
    }
    let builder = tracing_appender::non_blocking::NonBlockingBuilder::default()
        .buffered_lines_limit(1024)
        .lossy(true);
    let (writer, guard) = if let Some(directory) = &config.directory {
        std::fs::create_dir_all(directory).map_err(|e| format!("cannot create log directory: {e}"))?;
        builder.finish(tracing_appender::rolling::daily(directory, filename))
    } else {
        builder.finish(std::io::stderr())
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(writer)
        .try_init()
        .map_err(|e| e.to_string())?;
    Ok(guard)
}
