pub fn run() {
    // SAFETY: changes one signal before any thread exists. A lost connection must not stop a clean halfway.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let root = disk::elevation::without_password().then(device::Remote::root_here);
    device::serve(
        std::io::BufReader::new(std::io::stdin()),
        std::io::stdout(),
        root,
    );
}
