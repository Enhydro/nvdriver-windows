use nvdriver_cpl::backend::{GpuControlBackend, MockBackend};

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let use_mock = arguments
        .first()
        .is_some_and(|argument| argument == "--mock");
    if use_mock {
        arguments.remove(0);
    }

    if arguments.first().is_some_and(|argument| argument == "gui") {
        let result = run_gui(use_mock);
        if let Err(error) = result {
            eprintln!("nvdriver-cpl: {error}");
            std::process::exit(2);
        }
        return;
    }

    #[cfg(windows)]
    let backend: Result<Box<dyn GpuControlBackend>, String> = if use_mock {
        Ok(Box::new(MockBackend::default()))
    } else {
        Ok(Box::new(
            nvdriver_cpl::backend::WinBackend::for_diagnostics(),
        ))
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

#[cfg(windows)]
fn run_gui(use_mock: bool) -> Result<(), String> {
    let mut state = nvdriver_cpl::gui::GuiState::default();
    if use_mock {
        state.refresh(&mut MockBackend::default());
    } else {
        state.refresh(&mut nvdriver_cpl::backend::WinBackend::for_diagnostics());
    }
    nvdriver_cpl::gui::run_native(state)
}

#[cfg(not(windows))]
fn run_gui(_use_mock: bool) -> Result<(), String> {
    nvdriver_cpl::gui::run_native(nvdriver_cpl::gui::GuiState::default())
}
