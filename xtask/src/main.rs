use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        if args.len() > 1 && args[0] == "help" {
            return dispatch_help(&args[1]);
        }
        print_top_help();
        return ExitCode::SUCCESS;
    }

    let root = workspace_root();
    let (cmd, rest) = (&args[0], &args[1..]);

    let result = match cmd.as_str() {
        "build" => run_build(&root, rest),
        "test" => run_test(&root, rest),
        "circuits" => run_circuits(&root, rest),
        "deploy-check" => run_deploy_check(&root, rest),
        other => {
            eprintln!("Unknown subcommand: {other}\n");
            print_top_help();
            Err(2)
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code as u8),
    }
}

fn dispatch_help(sub: &str) -> ExitCode {
    match sub {
        "build" => print_build_help(),
        "test" => print_test_help(),
        "circuits" => print_circuits_help(),
        "deploy-check" => print_deploy_check_help(),
        _ => print_top_help(),
    }
    ExitCode::SUCCESS
}

fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or(manifest_dir)
}

fn print_top_help() {
    println!(
        "\
cargo xtask — cross-platform task runner for StellPoker

USAGE:
    cargo xtask <SUBCOMMAND> [OPTIONS]

SUBCOMMANDS:
    build           Build Rust workspace crates, WASM contracts, and frontend app
    test            Run workspace Rust tests and optional frontend tests
    circuits        Format-check, lint, compile, or test Noir circuits
    deploy-check    Verify toolchain prerequisites, targets, and network config
    help            Show help for a subcommand

Run `cargo xtask <SUBCOMMAND> --help` for subcommand options."
    );
}

fn print_build_help() {
    println!(
        "\
cargo xtask build — Build workspace crates and frontend

USAGE:
    cargo xtask build [OPTIONS]

OPTIONS:
    --release           Build Rust artifacts in release profile
    --contracts-only    Build Soroban contracts for wasm32-unknown-unknown only
    --skip-app          Skip Next.js frontend build in app/
    -h, --help          Show this help message"
    );
}

fn print_test_help() {
    println!(
        "\
cargo xtask test — Run workspace tests

USAGE:
    cargo xtask test [OPTIONS]

OPTIONS:
    -p, --package <PKG> Run cargo test for a single workspace package
    --include-app       Also run frontend unit tests in app/
    -h, --help          Show this help message"
    );
}

fn print_circuits_help() {
    println!(
        "\
cargo xtask circuits — Manage Noir circuits in circuits/

USAGE:
    cargo xtask circuits [OPTIONS]

OPTIONS:
    --check             Run `nargo fmt --check` and `nargo check --deny-warnings` (default)
    --compile           Compile all circuits with `nargo compile`
    --test              Run `nargo test` across all circuits
    --circuit <NAME>    Target a single circuit directory under circuits/
    -h, --help          Show this help message"
    );
}

fn print_deploy_check_help() {
    println!(
        "\
cargo xtask deploy-check — Verify prerequisites and deploy readiness

USAGE:
    cargo xtask deploy-check [OPTIONS]

OPTIONS:
    --network <NET>     Validate configuration for `local`, `testnet`, or `mainnet`
    -h, --help          Show this help message"
    );
}

fn has_help_flag(args: &[String]) -> bool {
    args.iter().any(|a| a == "-h" || a == "--help")
}

fn run_build(root: &Path, args: &[String]) -> Result<(), i32> {
    if has_help_flag(args) {
        print_build_help();
        return Ok(());
    }

    let mut release = false;
    let mut contracts_only = false;
    let mut skip_app = false;

    for arg in args {
        match arg.as_str() {
            "--release" => release = true,
            "--contracts-only" => contracts_only = true,
            "--skip-app" => skip_app = true,
            other => {
                eprintln!("Unknown option for build: {other}");
                return Err(2);
            }
        }
    }

    if contracts_only {
        let mut cmd_args = vec![
            "build",
            "--target",
            "wasm32-unknown-unknown",
            "-p",
            "poker-table",
            "-p",
            "zk-verifier",
            "-p",
            "committee-registry",
        ];
        if release {
            cmd_args.push("--release");
        }
        exec_cmd(root, "cargo", &cmd_args)?;
    } else {
        let mut cmd_args = vec!["build", "--workspace", "--exclude", "xtask"];
        if release {
            cmd_args.push("--release");
        }
        exec_cmd(root, "cargo", &cmd_args)?;
    }

    if !skip_app && !contracts_only {
        let npm = npm_bin();
        exec_cmd(&root.join("app"), npm, &["run", "build"])?;
    }

    Ok(())
}

fn run_test(root: &Path, args: &[String]) -> Result<(), i32> {
    if has_help_flag(args) {
        print_test_help();
        return Ok(());
    }

    let mut package: Option<String> = None;
    let mut include_app = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "-p" | "--package" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--package requires a value");
                    return Err(2);
                }
                package = Some(args[i].clone());
            }
            "--include-app" => include_app = true,
            other => {
                eprintln!("Unknown option for test: {other}");
                return Err(2);
            }
        }
        i += 1;
    }

    if let Some(pkg) = package.as_deref() {
        exec_cmd(root, "cargo", &["test", "-p", pkg])?;
    } else {
        exec_cmd(root, "cargo", &["test", "--workspace", "--exclude", "xtask"])?;
    }

    if include_app {
        let npm = npm_bin();
        exec_cmd(&root.join("app"), npm, &["test"])?;
    }

    Ok(())
}

fn run_circuits(root: &Path, args: &[String]) -> Result<(), i32> {
    if has_help_flag(args) {
        print_circuits_help();
        return Ok(());
    }

    let mut do_check = false;
    let mut do_compile = false;
    let mut do_test = false;
    let mut target_circuit: Option<String> = None;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--check" => do_check = true,
            "--compile" => do_compile = true,
            "--test" => do_test = true,
            "--circuit" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--circuit requires a directory name");
                    return Err(2);
                }
                target_circuit = Some(args[i].clone());
            }
            other => {
                eprintln!("Unknown option for circuits: {other}");
                return Err(2);
            }
        }
        i += 1;
    }

    if !do_check && !do_compile && !do_test {
        do_check = true;
    }

    if !command_exists("nargo", "--version") {
        eprintln!("nargo not found on PATH; install Noir (e.g. noirup -v 1.0.0-beta.17)");
        return Err(1);
    }

    let circuits = discover_circuits(root, target_circuit.as_deref())?;
    for dir in &circuits {
        let dir_str = dir.to_string_lossy().to_string();
        if do_check {
            exec_cmd(root, "nargo", &["fmt", "--check", "--program-dir", &dir_str])?;
            exec_cmd(
                root,
                "nargo",
                &["check", "--deny-warnings", "--program-dir", &dir_str],
            )?;
        }
        if do_compile && !dir.ends_with("lib") {
            exec_cmd(root, "nargo", &["compile", "--program-dir", &dir_str])?;
        }
        if do_test {
            exec_cmd(root, "nargo", &["test", "--program-dir", &dir_str])?;
        }
    }

    Ok(())
}

fn discover_circuits(root: &Path, filter: Option<&str>) -> Result<Vec<PathBuf>, i32> {
    let circuits_dir = root.join("circuits");
    if let Some(name) = filter {
        let single = circuits_dir.join(name);
        if !single.join("Nargo.toml").exists() {
            eprintln!("Circuit not found: {}", single.display());
            return Err(1);
        }
        return Ok(vec![single]);
    }

    let entries = fs::read_dir(&circuits_dir).map_err(|e| {
        eprintln!("Failed to read {}: {e}", circuits_dir.display());
        1
    })?;

    let mut libs = Vec::new();
    let mut programs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("Nargo.toml").exists() {
            if path.file_name().and_then(|n| n.to_str()) == Some("lib") {
                libs.push(path);
            } else {
                programs.push(path);
            }
        }
    }
    programs.sort();
    libs.extend(programs);
    Ok(libs)
}

fn run_deploy_check(root: &Path, args: &[String]) -> Result<(), i32> {
    if has_help_flag(args) {
        print_deploy_check_help();
        return Ok(());
    }

    let mut network = String::from("local");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--network" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--network requires a value (local|testnet|mainnet)");
                    return Err(2);
                }
                network = args[i].clone();
            }
            other => {
                eprintln!("Unknown option for deploy-check: {other}");
                return Err(2);
            }
        }
        i += 1;
    }

    println!("=== StellPoker deploy-check ({network}) ===");
    let mut failures = 0;

    for (label, bin) in [("git", "git"), ("rustc", "rustc"), ("cargo", "cargo")] {
        if check_tool(label, bin, "--version") {
            println!("  [OK] {label}");
        } else {
            eprintln!("  [FAIL] {label} not found on PATH");
            failures += 1;
        }
    }

    if has_wasm_target() {
        println!("  [OK] wasm32-unknown-unknown target");
    } else {
        eprintln!("  [FAIL] wasm32-unknown-unknown target missing (run: rustup target add wasm32-unknown-unknown)");
        failures += 1;
    }

    for (label, bin) in [
        ("stellar", "stellar"),
        ("nargo", "nargo"),
        ("node", "node"),
    ] {
        if check_tool(label, bin, "--version") {
            println!("  [OK] {label}");
        } else {
            println!("  [WARN] {label} not found on PATH");
        }
    }

    if !root.join("circuits").exists() || !root.join("contracts").exists() {
        eprintln!("  [FAIL] Expected contracts/ and circuits/ directories under {}", root.display());
        failures += 1;
    }

    if network == "mainnet" {
        match env::var("DEPLOYER_SECRET") {
            Ok(val) if val.starts_with('S') && val.len() == 56 => {
                println!("  [OK] DEPLOYER_SECRET format valid");
            }
            _ => {
                eprintln!("  [FAIL] DEPLOYER_SECRET must be set to a valid S... Stellar secret key for mainnet");
                failures += 1;
            }
        }
    } else if network != "local" && network != "testnet" {
        eprintln!("  [FAIL] Unsupported network '{network}' (expected local, testnet, or mainnet)");
        failures += 1;
    }

    if failures > 0 {
        Err(1)
    } else {
        println!("All required deploy checks passed.");
        Ok(())
    }
}

fn npm_bin() -> &'static str {
    if cfg!(windows) {
        "npm.cmd"
    } else {
        "npm"
    }
}

fn command_exists(bin: &str, version_arg: &str) -> bool {
    check_tool(bin, bin, version_arg)
}

fn check_tool(_label: &str, bin: &str, version_arg: &str) -> bool {
    Command::new(bin)
        .arg(version_arg)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn has_wasm_target() -> bool {
    Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|line| line.trim() == "wasm32-unknown-unknown")
        })
        .unwrap_or(false)
}

fn exec_cmd(cwd: &Path, bin: &str, args: &[&str]) -> Result<(), i32> {
    println!("+ ({}) {} {}", cwd.display(), bin, args.join(" "));
    let status = Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .status()
        .map_err(|e| {
            eprintln!("Failed to execute {bin}: {e}");
            1
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(status.code().unwrap_or(1))
    }
}
