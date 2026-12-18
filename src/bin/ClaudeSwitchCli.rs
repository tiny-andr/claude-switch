//! Console front end for agents and scripts. All behavior lives in `claude_switch::cli` so the
//! GUI, CLI and tests share one service/lock contract. No GUI libraries are started here.

fn main() {
    std::process::exit(claude_switch::cli::run(std::env::args_os().skip(1)));
}