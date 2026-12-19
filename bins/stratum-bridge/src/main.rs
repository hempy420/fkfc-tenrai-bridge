use std::process::ExitCode;
use tenrai_mining::console::{self, LogOptions};
use tenrai_stratum_bridge::{BridgeConfig, Control, LogSink, Stop};

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(error) = tenrai_transport::install_pinned_provider() {
        eprintln!("cannot configure post-quantum TLS: {error}");
        return console::failure_exit();
    }
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let cli = match tenrai_stratum_bridge::parse_cli(args.clone()) {
        Ok(cli) => cli,
        Err(error) => {
            return match error.downcast::<clap::Error>() {
                Ok(error) => console::usage_exit(&error),
                Err(error) => {
                    eprintln!("{error:#}");
                    console::failure_exit()
                }
            };
        }
    };
    let logs = LogSink::default();
    let writer = console::BoxMakeWriter::new({
        let logs = logs.clone();
        move || logs.writer()
    });
    let options = LogOptions {
        targets: &["tenrai_stratum_bridge", "tenrai_mining"],
        debug: cli.debug,
        color: !cli.no_color,
        file: cli.log_file.as_deref(),
        stderr: false,
    };
    if let Err(error) = console::init_to(options, writer) {
        eprintln!("cannot start logging: {error}");
        return console::failure_exit();
    }
    let result = match BridgeConfig::from_cli(&cli) {
        Ok(config) if cli.check => tenrai_stratum_bridge::check(&config)
            .await
            .map(|()| Stop::Stopped),
        Ok(config) => match Control::from_cli(&cli, args.clone(), logs) {
            Ok(control) => tenrai_stratum_bridge::run_with(config, control).await,
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    match result {
        Ok(Stop::Restart) => start_again(&args),
        Ok(Stop::Stopped) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            console::failure_exit()
        }
    }
}

/// Replaces this process with a fresh start of the same command line, so the saved settings are
/// read. The process id stays, so a service manager sees one unbroken run.
#[cfg(unix)]
fn start_again(args: &[std::ffi::OsString]) -> ExitCode {
    use std::os::unix::process::CommandExt;
    let program = std::env::current_exe()
        .ok()
        .filter(|path| path.is_file())
        .or_else(|| args.first().map(std::path::PathBuf::from));
    let Some(program) = program else {
        eprintln!("cannot find the program to start again; start it by hand");
        return console::failure_exit();
    };
    let error = std::process::Command::new(&program)
        .args(args.iter().skip(1))
        .exec();
    eprintln!("cannot start {} again: {error}", program.display());
    console::failure_exit()
}

#[cfg(not(unix))]
fn start_again(_args: &[std::ffi::OsString]) -> ExitCode {
    println!("The bridge has stopped. Start it again to use the saved settings.");
    ExitCode::SUCCESS
}
