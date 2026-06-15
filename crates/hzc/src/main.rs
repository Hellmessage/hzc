//! hzc — aPLib 压缩/解压 CLI，支持加密多文件归档。

#![forbid(unsafe_code)]

mod archive;
mod crypto;

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

fn show_syntax() {
    eprintln!(
        "用法 / Syntax:\n\n\
         \x20 加密压缩  :  hzc -p <密码> -c <源文件> [-c <更多文件>...] -o <输出归档>\n\
         \x20 解密解压  :  hzc -p <密码> -d <归档文件> -o <输出目录>\n\n\
         \x20 单文件压缩 (无加密):  hzc c <文件> <压缩输出>\n\
         \x20 单文件解压 (无加密):  hzc d <压缩文件> <解压输出>\n\n\
         \x20 压缩速度档 (任意位置可加):\n\
         \x20   (默认)        optimal — 最佳压缩比,大文件较慢/吃内存\n\
         \x20   --fast    / -f   lazy    — 快很多,比率约差 1%,流式低内存\n\
         \x20   --fastest / -ff  greedy  — 最快,比率约差 2%,流式低内存\n"
    );
}

/// Strip the global `--fast` / `--fastest` speed flag from `args` (it may appear
/// anywhere) and return the chosen parser. Default is `optimal`.
fn extract_parser_flag(args: &mut Vec<String>) -> hzc_core::Parser {
    let mut parser = hzc_core::Parser::Optimal;
    args.retain(|a| match a.as_str() {
        "--fast" | "-f" => {
            parser = hzc_core::Parser::Lazy;
            false
        }
        "--fastest" | "-ff" => {
            parser = hzc_core::Parser::Greedy;
            false
        }
        _ => true,
    });
    parser
}

fn ratio(x: usize, y: usize) -> usize {
    if y == 0 {
        return 0;
    }
    if x <= usize::MAX / 100 {
        (x * 100) / y
    } else {
        x / (y / 100).max(1)
    }
}

struct Progress {
    last_printed: usize,
}

impl hzc_core::ProgressCallback for Progress {
    fn on_progress(&mut self, insize: usize, inpos: usize, outpos: usize) -> bool {
        if inpos.saturating_sub(self.last_printed) > insize / 20 {
            let _ = io::stderr().lock().write_fmt(format_args!(
                "\rcompressed {} -> {} bytes ({}% done)",
                inpos,
                outpos,
                ratio(inpos, insize)
            ));
            self.last_printed = inpos;
        }
        true
    }
}

fn compress_file(oldname: &Path, packed: &Path, parser: hzc_core::Parser) -> io::Result<()> {
    let data = fs::read(oldname)?;
    let insize = data.len();
    if insize == 0 {
        eprintln!("\nERR: input file is empty");
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty input"));
    }

    let start = Instant::now();
    let mut progress = Progress { last_printed: 0 };
    let mut dst = vec![0u8; 24 + hzc_core::max_packed_size(insize)];
    let mut workmem = vec![0u32; hzc_core::WORKMEM_WORDS];
    let outsize =
        hzc_core::safe_pack_with(&data, &mut dst, &mut workmem, parser, Some(&mut progress))
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("compression error: {e}")))?;
    let elapsed = start.elapsed().as_secs_f64();

    fs::write(packed, &dst[..outsize])?;
    eprintln!(
        "\rCompressed {} -> {} bytes ({}%) in {:.2} seconds",
        insize,
        outsize,
        ratio(outsize, insize),
        elapsed
    );
    Ok(())
}

fn decompress_file(packed: &Path, newname: &Path) -> io::Result<()> {
    let packed_data = fs::read(packed)?;
    let depacked_size = hzc_core::safe_get_orig_size(&packed_data)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("bad header: {e}")))?;

    let start = Instant::now();
    let mut data = vec![0u8; depacked_size];
    let outsize = hzc_core::safe_depack(&packed_data, &mut data)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("decompression error: {e}")))?;
    let elapsed = start.elapsed().as_secs_f64();

    // `safe_depack` already verifies the written size against the header
    // (Error::SizeMismatch) and the CRC, so no extra length check is needed.
    fs::write(newname, &data[..outsize])?;
    eprintln!(
        "Decompressed {} -> {} bytes in {:.2} seconds",
        packed_data.len(),
        outsize,
        elapsed
    );
    Ok(())
}

struct NewCli {
    password: Option<String>,
    compress_sources: Vec<PathBuf>,
    decompress_input: Option<PathBuf>,
    output: Option<PathBuf>,
}

fn parse_new_cli(args: &[String]) -> Result<NewCli, String> {
    let mut cli = NewCli {
        password: None,
        compress_sources: Vec::new(),
        decompress_input: None,
        output: None,
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-p" | "--password" => {
                i += 1;
                let pw = args.get(i).ok_or("missing value for -p")?;
                cli.password = Some(pw.clone());
            }
            "-c" | "--compress" => {
                i += 1;
                let path = args.get(i).ok_or("missing value for -c")?;
                cli.compress_sources.push(PathBuf::from(path));
            }
            "-d" | "--decompress" => {
                i += 1;
                let path = args.get(i).ok_or("missing value for -d")?;
                cli.decompress_input = Some(PathBuf::from(path));
            }
            "-o" | "--output" => {
                i += 1;
                let path = args.get(i).ok_or("missing value for -o")?;
                cli.output = Some(PathBuf::from(path));
            }
            "-h" | "--help" => return Err("help".into()),
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }
    Ok(cli)
}

fn run_new_cli(cli: NewCli, parser: hzc_core::Parser) -> io::Result<()> {
    let password = cli
        .password
        .filter(|p| !p.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "password required (-p)"))?;
    let output = cli
        .output
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "output required (-o)"))?;

    if !cli.compress_sources.is_empty() {
        if cli.decompress_input.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot use -c and -d together",
            ));
        }
        if output.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "compress output must be a file path, not a directory",
            ));
        }
        let entries = archive::collect_entries(&cli.compress_sources)?;
        archive::write_archive(&output, &password, &entries, parser)
    } else if let Some(input) = cli.decompress_input {
        if !output.is_dir() && output.exists() && output.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "decompress output must be a directory",
            ));
        }
        archive::extract_archive(&input, &password, &output)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "specify -c <source> or -d <archive>",
        ))
    }
}

fn run_legacy_cli(args: &[String], parser: hzc_core::Parser) -> io::Result<()> {
    if args.len() != 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wrong argument count",
        ));
    }
    let mode = args[1].as_str();
    let input = Path::new(&args[2]);
    let output = Path::new(&args[3]);
    match mode {
        "c" | "C" => compress_file(input, output, parser),
        "d" | "D" => decompress_file(input, output),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "unknown mode")),
    }
}

fn main() -> ExitCode {
    eprintln!(
        "hzc, aPLib compression library (Rust port)\n\
         Original aPLib © 1998-2014 Joergen Ibsen (www.ibsensoftware.com)\n"
    );

    let mut args: Vec<String> = std::env::args().collect();
    // `--fast` / `--fastest` are global speed flags valid in either CLI mode;
    // pull them out before dispatch so both parsers see clean positional args.
    let parser = extract_parser_flag(&mut args);
    if args.len() < 2 {
        show_syntax();
        return ExitCode::from(1);
    }

    let result = if args[1].starts_with('-') {
        match parse_new_cli(&args) {
            Ok(cli) => run_new_cli(cli, parser),
            Err(ref e) if e == "help" => {
                show_syntax();
                return ExitCode::SUCCESS;
            }
            Err(e) => Err(io::Error::new(io::ErrorKind::InvalidInput, e)),
        }
    } else {
        if args.len() != 4 {
            show_syntax();
            return ExitCode::from(1);
        }
        run_legacy_cli(&args, parser)
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\nERR: {e}");
            ExitCode::from(1)
        }
    }
}
