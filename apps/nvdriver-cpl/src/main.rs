use nvdriver_cpl::backend::{GpuControlBackend, MockBackend};

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let use_mock = arguments
        .first()
        .is_some_and(|argument| argument == "--mock");
    if use_mock {
        arguments.remove(0);
    }

    #[cfg(windows)]
    let backend: Result<Box<dyn GpuControlBackend>, String> = if use_mock {
        Ok(Box::new(MockBackend::default()))
    } else {
        nvdriver_cpl::backend::WinBackend::connect()
            .map(|backend| Box::new(backend) as Box<dyn GpuControlBackend>)
            .map_err(|error| error.to_string())
    };

    #[cfg(not(windows))]
    let backend: Result<Box<dyn GpuControlBackend>, String> = {
        let _ = use_mock;
        Ok(Box::new(MockBackend::default()))
    };

    match backend.and_then(|mut backend| nvdriver_cpl::cli::run(&arguments, backend.as_mut())) {
        Ok(output) => print!("{output}"),
        Err(error) => {
            eprintln!("nvdriver-cpl: {error}");
            std::process::exit(2);
        }
    }
}
