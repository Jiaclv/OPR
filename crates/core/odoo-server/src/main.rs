//! Port of `odoo/__main__.py`: the `odoo` command.

fn main() {
    // The command dispatch of odoo/cli/command.py (unit: cli) owns everything
    // after this line; the runtime is created here because `main` must be sync.
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("cannot create the tokio runtime")
        .block_on(async {
            let code = odoo_service::cli_command::main(std::env::args().collect()).await;
            std::process::exit(code);
        });
}
