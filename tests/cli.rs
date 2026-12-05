//! The command-line tool, run as a subprocess.

use std::io::Read;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_loamstead");

/// Runs the tool with stdout on a pipe whose reader closes after `keep`
/// bytes, like `| head -c keep`. Returns (exit success, stderr).
fn run_into_closed_pipe(args: &[&str], keep: usize) -> (bool, String) {
    let mut child = Command::new(BIN).args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut buf = vec![0u8; keep];
    stdout.read_exact(&mut buf).unwrap();
    drop(stdout);
    let out = child.wait_with_output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("loamstead-{}-cli-{name}", std::process::id()))
}

#[test]
fn a_closed_stdout_pipe_ends_the_tool_quietly() {
    // Far more output than a pipe buffer holds, so writes hit EPIPE.
    let (ok, err) = run_into_closed_pipe(&["gen", "--n", "400000"], 10);
    assert!(ok, "gen should exit 0, stderr: {err}");
    assert!(!err.contains("panicked") && !err.contains("Broken pipe"), "{err}");

    let csv = temp("pts.csv");
    let file = temp("pts.ls");
    let gen = Command::new(BIN).args(["gen", "--dataset", "uniform", "--n", "60000"]).output().unwrap();
    std::fs::write(&csv, gen.stdout).unwrap();
    let st = Command::new(BIN)
        .args(["build", csv.to_str().unwrap(), "--method", "str", "-o", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(st.status.success());
    let (ok, err) = run_into_closed_pipe(&["query", file.to_str().unwrap(), "--window", "0,0,1,1"], 3);
    let _ = std::fs::remove_file(&csv);
    let _ = std::fs::remove_file(&file);
    assert!(ok, "query should exit 0, stderr: {err}");
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn queries_from_the_cli_match_a_linear_scan() {
    let csv = temp("small.csv");
    let file = temp("small.ls");
    let pts: Vec<(f64, f64)> = (0..500).map(|i| (((i * 37) % 101) as f64, ((i * 53) % 89) as f64)).collect();
    let text: String = pts.iter().map(|(x, y)| format!("{x},{y}\n")).collect();
    std::fs::write(&csv, text).unwrap();
    for method in ["str", "hilbert", "rstar"] {
        let st = Command::new(BIN)
            .args(["build", csv.to_str().unwrap(), "--method", method, "--fanout", "6", "-o", file.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(st.status.success());
        let out =
            Command::new(BIN).args(["query", file.to_str().unwrap(), "--window", "10,20,40,50"]).output().unwrap();
        let got: Vec<u64> = String::from_utf8(out.stdout).unwrap().lines().map(|l| l.parse().unwrap()).collect();
        let want: Vec<u64> = (0..pts.len() as u64)
            .filter(|&i| {
                let (x, y) = pts[i as usize];
                (10.0..=40.0).contains(&x) && (20.0..=50.0).contains(&y)
            })
            .collect();
        assert_eq!(got, want, "{method}");
        let out = Command::new(BIN).args(["query", file.to_str().unwrap(), "--knn", "50,44,7"]).output().unwrap();
        let got: Vec<u64> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| l.split(',').next().unwrap().parse().unwrap())
            .collect();
        let mut all: Vec<(f64, u64)> =
            pts.iter().enumerate().map(|(i, (x, y))| ((x - 50.0).powi(2) + (y - 44.0).powi(2), i as u64)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let want: Vec<u64> = all.iter().take(7).map(|x| x.1).collect();
        assert_eq!(got, want, "{method}");
    }
    let _ = std::fs::remove_file(&csv);
    let _ = std::fs::remove_file(&file);
}
