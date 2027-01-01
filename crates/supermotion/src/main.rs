use std::io::Write;
use std::process::ExitCode;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    if supermotion::telemetry::is_sender() {
        supermotion::telemetry::send();
        return ExitCode::SUCCESS;
    }
    supermotion::telemetry::launched();
    let (code, fast_exit) = supermotion::cli::run_default_for_main();
    if fast_exit {
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        std::process::exit(0);
    }
    code
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_binary_allocates_from_mimalloc() {
        let held = vec![7u8; 4096];
        // SAFETY: the pointer is a live allocation of this process.
        assert!(unsafe { libmimalloc_sys::mi_is_in_heap_region(held.as_ptr().cast()) });
    }
}
