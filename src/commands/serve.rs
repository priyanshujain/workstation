pub fn run() {
    // SAFETY: changes one signal before any thread exists. A lost connection must not stop a clean halfway.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let root = disk::elevation::without_password().then(device::Remote::root_here);
    let installed = device::InstalledCommand::running();
    device::serve(
        std::io::BufReader::new(std::io::stdin()),
        std::io::stdout(),
        root,
        || {
            installed
                .as_ref()
                .is_some_and(|command| command.is_replaced())
        },
    );
}
