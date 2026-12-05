//! Command-line front end: build a file from CSV, query it, run benchmarks.

mod bench;

use loamstead::data::{generate, Dataset};
use loamstead::disk::PagedFile;
use loamstead::{BulkMethod, Params, Pred, RTree, Rect};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage:
  loamstead build <points.csv> --method str|hilbert|rstar [-o out.ls] [--fanout M]
  loamstead query <file.ls> --window x0,y0,x1,y1 [--pred intersects|contains|within]
  loamstead query <file.ls> --knn x,y,k
  loamstead gen --dataset uniform|clustered|skewed|roads --n N [--seed S]
  loamstead bench [--n N] [--queries Q] [--out results.md]

CSV rows are `x,y` (id = row number) or `id,x,y`; a non-numeric first row is skipped.";

/// Why a command stopped: a message for the user, or a failed write.
pub(crate) enum Fail {
    Msg(String),
    Io(io::Error),
}
impl From<String> for Fail {
    fn from(s: String) -> Self {
        Fail::Msg(s)
    }
}
impl From<&str> for Fail {
    fn from(s: &str) -> Self {
        Fail::Msg(s.to_string())
    }
}
impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Fail::Io(e)
    }
}
pub(crate) type Res = Result<(), Fail>;

/// A line on stderr. Never panics, even if stderr is a closed pipe.
pub(crate) fn note(msg: std::fmt::Arguments) {
    let _ = writeln!(io::stderr(), "{msg}");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let result = match args.first().map(String::as_str) {
        Some("build") => build(&args[1..], &mut out),
        Some("query") => query(&args[1..], &mut out),
        Some("gen") => gen(&args[1..], &mut out),
        Some("bench") => bench::run(&args[1..], &mut out),
        _ => Err(USAGE.into()),
    }
    .and_then(|()| out.flush().map_err(Fail::Io));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // The reader went away (`| head`): stop quietly, like other filters.
        Err(Fail::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(Fail::Io(e)) => {
            note(format_args!("write failed: {e}"));
            ExitCode::FAILURE
        }
        Err(Fail::Msg(m)) => {
            note(format_args!("{m}"));
            ExitCode::FAILURE
        }
    }
}

/// Value of `--name` in `args`.
pub(crate) fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn numbers(s: &str, n: usize, what: &str) -> Result<Vec<f64>, String> {
    let v: Result<Vec<f64>, _> = s.split(',').map(|x| x.trim().parse::<f64>()).collect();
    match v {
        Ok(v) if v.len() == n && v.iter().all(|x| x.is_finite()) => Ok(v),
        _ => Err(format!("{what} needs {n} comma-separated numbers, got `{s}`")),
    }
}

fn read_csv(path: &Path) -> Result<Vec<(Rect<f64, 2>, u64)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parsed: Result<Vec<f64>, _> = line.split(',').map(|c| c.trim().parse::<f64>()).collect();
        let Ok(v) = parsed else {
            if line_no == 0 {
                continue; // header
            }
            return Err(format!("line {}: not numeric: {line}", line_no + 1));
        };
        let (id, x, y) = match v.len() {
            2 => (out.len() as u64, v[0], v[1]),
            3 if v[0] >= 0.0 && v[0].fract() == 0.0 => (v[0] as u64, v[1], v[2]),
            _ => return Err(format!("line {}: expected x,y or id,x,y", line_no + 1)),
        };
        if !x.is_finite() || !y.is_finite() {
            return Err(format!("line {}: coordinates must be finite", line_no + 1));
        }
        out.push((Rect::point([x, y]), id));
    }
    Ok(out)
}

fn build(args: &[String], out: &mut impl Write) -> Res {
    let input = args.first().filter(|a| !a.starts_with('-')).ok_or(USAGE)?;
    let method = flag(args, "--method").unwrap_or("str");
    let fanout: usize = flag(args, "--fanout").unwrap_or("32").parse().map_err(|_| "bad --fanout")?;
    let cap = loamstead::disk::node_capacity(2);
    if !(4..=cap).contains(&fanout) {
        return Err(format!("--fanout must be 4..={cap}").into());
    }
    let path: PathBuf = flag(args, "-o").map(PathBuf::from).unwrap_or_else(|| Path::new(input).with_extension("ls"));
    let items = read_csv(Path::new(input))?;
    let n = items.len();
    let t0 = std::time::Instant::now();
    let mut tree = match method {
        "str" => RTree::bulk_load(Params::rstar(fanout), items, BulkMethod::Str),
        "hilbert" => RTree::bulk_load(Params::rstar(fanout), items, BulkMethod::Hilbert),
        "rstar" => {
            let mut t = RTree::new(Params::rstar(fanout));
            for (r, id) in items {
                t.insert(r, id);
            }
            t
        }
        other => return Err(format!("unknown method `{other}` (str, hilbert, rstar)").into()),
    };
    let built = t0.elapsed();
    let mut pf = PagedFile::create(&path, 16).map_err(|e| format!("{}: {e}", path.display()))?;
    let pages = tree.save(&mut pf).map_err(|e| e.to_string())?;
    writeln!(
        out,
        "{n} points, method {method}, fanout {fanout}: height {}, {} nodes, built in {:.1} ms, {pages} pages written to {}",
        tree.height(),
        tree.node_count(),
        built.as_secs_f64() * 1e3,
        path.display()
    )?;
    Ok(())
}

fn query(args: &[String], out: &mut impl Write) -> Res {
    let file = args.first().filter(|a| !a.starts_with('-')).ok_or(USAGE)?;
    let mut pf = PagedFile::open(Path::new(file), 64).map_err(|e| format!("{file}: {e}"))?;
    if let Some(w) = flag(args, "--window") {
        let v = numbers(w, 4, "--window")?;
        let pred = match flag(args, "--pred").unwrap_or("intersects") {
            "intersects" => Pred::Intersects,
            "contains" => Pred::Contains,
            "within" => Pred::Within,
            other => return Err(format!("unknown predicate `{other}`").into()),
        };
        let q = Rect::new([v[0], v[1]], [v[2], v[3]]);
        let reads = pf.stats.page_reads;
        let (ids, nodes) = pf.window(&q, pred).map_err(|e| e.to_string())?;
        for id in &ids {
            writeln!(out, "{id}")?;
        }
        out.flush()?;
        note(format_args!("{} results, {nodes} nodes visited, {} page reads", ids.len(), pf.stats.page_reads - reads));
    } else if let Some(k) = flag(args, "--knn") {
        let v = numbers(k, 3, "--knn")?;
        if v[2] < 1.0 || v[2].fract() != 0.0 {
            return Err("k must be a positive integer".into());
        }
        let reads = pf.stats.page_reads;
        let res = pf.knn(&[v[0], v[1]], v[2] as usize).map_err(|e| e.to_string())?;
        for (id, d2) in &res {
            writeln!(out, "{id},{}", d2.sqrt())?;
        }
        out.flush()?;
        note(format_args!("{} results, {} page reads", res.len(), pf.stats.page_reads - reads));
    } else {
        return Err(USAGE.into());
    }
    Ok(())
}

fn gen(args: &[String], out: &mut impl Write) -> Res {
    let n: usize = flag(args, "--n").unwrap_or("1000").parse().map_err(|_| "bad --n")?;
    let seed: u64 = flag(args, "--seed").unwrap_or("1").parse().map_err(|_| "bad --seed")?;
    let ds = match flag(args, "--dataset").unwrap_or("uniform") {
        "uniform" => Dataset::Uniform,
        "clustered" => Dataset::Clustered,
        "skewed" => Dataset::Skewed,
        "roads" => Dataset::Roads,
        other => return Err(format!("unknown dataset `{other}`").into()),
    };
    writeln!(out, "id,x,y")?;
    for (r, id) in generate::<2>(ds, n, seed) {
        let c = r.center();
        writeln!(out, "{id},{},{}", c[0], c[1])?;
    }
    Ok(())
}
