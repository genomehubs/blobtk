extern crate atty;
use std::collections::HashSet;
use std::fs::{create_dir_all, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Result, Write};
use std::path::{Path, PathBuf};

use crate::utils::styled_bytes_progress_bar;
use flate2::read::{GzDecoder, MultiGzDecoder};
use flate2::write;
use flate2::Compression;
use indicatif::ProgressBar;
use std::ffi::OsStr;
use std::io::Read;

struct ProgressRead<R: Read> {
    inner: R,
    pb: Option<ProgressBar>,
    total: Option<u64>,
    finished: bool,
    label: Option<String>,
}

impl<R: Read> ProgressRead<R> {
    fn new(inner: R, pb: Option<ProgressBar>, total: Option<u64>, label: Option<String>) -> Self {
        ProgressRead {
            inner,
            pb,
            total,
            finished: false,
            label,
        }
    }
}

impl<R: Read> Read for ProgressRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            if let Some(pb) = &self.pb {
                if !self.finished {
                    pb.inc(n as u64);
                    // If we know the total content length, finish when we've
                    // reached it so the final message is shown even if the
                    // wrapped decoder doesn't issue a zero-length read.
                    if let Some(total) = self.total {
                        if pb.position() >= total {
                            let pos = pb.position();
                            pb.finish();
                            if let Some(lbl) = &self.label {
                                let _ = eprintln!("Downloaded {} bytes from {}", pos, lbl);
                            } else {
                                let _ = eprintln!("Downloaded {} bytes", pos);
                            }
                            self.finished = true;
                        }
                    }
                }
            }
        } else {
            if let Some(pb) = &self.pb {
                if !self.finished {
                    // Replace the progress bar with a final message so the
                    // completed report is preserved and not overwritten by
                    // subsequent progress bars.
                    let pos = pb.position();
                    pb.finish();
                    if let Some(lbl) = &self.label {
                        let _ = eprintln!("Downloaded {} bytes from {}", pos, lbl);
                    } else {
                        let _ = eprintln!("Downloaded {} bytes", pos);
                    }
                    self.finished = true;
                }
            }
        }
        Ok(n)
    }
}

fn expand_home(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();

    if s == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
    }

    if let Ok(rest) = path.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        return home.join(rest);
    }

    path.to_path_buf()
}

fn read_stdin() -> Vec<Vec<u8>> {
    let stdin = io::stdin();
    let mut list: Vec<Vec<u8>> = vec![];
    if atty::is(atty::Stream::Stdin) {
        eprintln!("No input on STDIN!");
        return list;
    }
    for line in stdin.lock().lines() {
        let line_as_vec = match line {
            Err(why) => panic!("couldn't read line: {}", why),
            Ok(l) => l.as_bytes().to_vec(),
        };
        list.push(line_as_vec)
    }
    list
}

pub fn read_lines<P>(filename: P) -> io::Result<io::Lines<io::BufReader<File>>>
where
    P: AsRef<Path>,
{
    let path = expand_home(filename.as_ref());
    let file = File::open(path)?;
    Ok(io::BufReader::new(file).lines())
}

fn read_file(file_path: &PathBuf) -> Vec<Vec<u8>> {
    let mut output: Vec<Vec<u8>> = vec![];
    if let Ok(lines) = read_lines(file_path) {
        for line in lines {
            let line_as_vec = match line {
                Err(why) => panic!("couldn't read line: {}", why),
                Ok(l) => l.as_bytes().to_vec(),
            };
            output.push(line_as_vec)
        }
    }
    output
}

pub fn get_list(file_path: &Option<PathBuf>) -> HashSet<Vec<u8>> {
    let list = match file_path {
        None => vec![],
        Some(p) if p == Path::new("-") => read_stdin(),
        Some(_) => read_file(file_path.as_ref().unwrap()),
    };
    HashSet::from_iter(list)
}

pub fn get_file_writer(file_path: &PathBuf, append: bool) -> Box<dyn Write> {
    let file_path = &expand_home(file_path);

    if let Some(parent) = file_path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(e) = create_dir_all(file_path.parent().unwrap()) {
                panic!(
                    "couldn't create directory {}: {}",
                    file_path.parent().unwrap().display(),
                    e
                );
            }
        }
    }
    let file = if append {
        match OpenOptions::new().append(true).open(file_path) {
            Err(why) => panic!("couldn't open {}: {}", file_path.display(), why),
            Ok(file) => file,
        }
    } else {
        match File::create(file_path) {
            Err(why) => panic!("couldn't open {}: {}", file_path.display(), why),
            Ok(file) => file,
        }
    };

    let writer: Box<dyn Write> = if file_path.extension() == Some(OsStr::new("gz")) {
        Box::new(BufWriter::with_capacity(
            128 * 1024,
            write::GzEncoder::new(file, Compression::default()),
        ))
    } else {
        Box::new(BufWriter::with_capacity(128 * 1024, file))
    };
    writer
}

pub fn get_writer(file_path: &Option<PathBuf>) -> Box<dyn Write> {
    let writer: Box<dyn Write> = match file_path {
        Some(path) if path == Path::new("-") => Box::new(BufWriter::new(io::stdout().lock())),
        Some(path) => {
            // create_dir_all(path.parent().unwrap()).unwrap();
            get_file_writer(path, false)
        }
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    writer
}

pub fn get_append_writer(file_path: &Option<PathBuf>) -> Box<dyn Write> {
    let writer: Box<dyn Write> = match file_path {
        Some(path) if path == Path::new("-") => Box::new(BufWriter::new(io::stdout().lock())),
        Some(path) => {
            // create_dir_all(path.parent().unwrap()).unwrap();
            get_file_writer(path, true)
        }
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    writer
}

pub fn get_csv_writer(file_path: &Option<PathBuf>, delimiter: u8) -> csv::Writer<Box<dyn Write>> {
    let file_writer = get_writer(file_path);
    if delimiter == b'\t' {
        csv::WriterBuilder::new()
            .delimiter(b'\t')
            .from_writer(file_writer)
    } else {
        csv::WriterBuilder::new().from_writer(file_writer)
    }
}

/// Return a BufRead object for a given file path.
/// If the file path has a `.gz` extension, the file is decompressed on the fly.
pub fn local_file_reader(path: PathBuf) -> io::Result<Box<dyn BufRead>> {
    let path = expand_home(path.as_ref());
    let file = File::open(&path)?;

    if path.extension() == Some(OsStr::new("gz")) {
        Ok(Box::new(BufReader::new(GzDecoder::new(file))))
    } else {
        Ok(Box::new(BufReader::new(file)))
    }
}

/// Return a BufRead object for a given URL path.
/// For gzipped files: decompresses into memory first, then provides BufRead.
/// This avoids line truncation issues with streaming decompressed gzip data.
pub fn remote_file_reader(url: &str) -> io::Result<Box<dyn BufRead>> {
    use std::io::Cursor;

    let response = reqwest::blocking::get(url.to_string())
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
    if response.status().is_success() {
        let content_len = response.content_length();
        let is_gz_ext = url.ends_with(".gz");
        let is_gz_encoding = response
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_lowercase().contains("gzip") || s.to_lowercase().contains("x-gzip"))
            .unwrap_or(false);

        if is_gz_ext || is_gz_encoding {
            // For gzipped: read compressed bytes, then decompress into memory
            if let Some(len) = content_len {
                eprintln!("Downloading {} bytes from {}", len, url);
            }
            let compressed = response
                .bytes()
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

            // Decompress into memory; use MultiGzDecoder to handle
            // concatenated (multi-member) gzip files
            let cursor = Cursor::new(compressed.to_vec());
            let mut decoder = MultiGzDecoder::new(cursor);
            let mut decompressed = Vec::new();
            std::io::Read::read_to_end(&mut decoder, &mut decompressed)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

            Ok(Box::new(BufReader::with_capacity(
                256 * 1024,
                Cursor::new(decompressed),
            )))
        } else {
            // For uncompressed streams: use streaming with progress tracking
            let pb = content_len.map(|len| styled_bytes_progress_bar(len, url));
            let reader = ProgressRead::new(response, pb, content_len, Some(url.to_string()));
            Ok(Box::new(BufReader::with_capacity(256 * 1024, reader)))
        }
    } else {
        // Fallback: try without .gz extension
        let response = reqwest::blocking::get(url.to_string().replace(".gz", ""))
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        if response.status().is_success() {
            let content_len = response.content_length();
            let is_gz_encoding = response
                .headers()
                .get(reqwest::header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_lowercase().contains("gzip") || s.to_lowercase().contains("x-gzip"))
                .unwrap_or(false);

            if is_gz_encoding {
                // Gzipped: decompress into memory
                if let Some(len) = content_len {
                    eprintln!("Downloading {} bytes from {}", len, url);
                }
                let compressed = response
                    .bytes()
                    .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

                let cursor = Cursor::new(compressed.to_vec());
                let mut decoder = MultiGzDecoder::new(cursor);
                let mut decompressed = Vec::new();
                std::io::Read::read_to_end(&mut decoder, &mut decompressed)
                    .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

                Ok(Box::new(BufReader::with_capacity(
                    256 * 1024,
                    Cursor::new(decompressed),
                )))
            } else {
                // Uncompressed: stream with progress tracking
                let pb = content_len.map(|len| styled_bytes_progress_bar(len, url));
                let reader = ProgressRead::new(response, pb, content_len, Some(url.to_string()));
                Ok(Box::new(BufReader::with_capacity(256 * 1024, reader)))
            }
        } else {
            Err(io::Error::other(format!(
                "Failed to fetch file: {}",
                response.status()
            )))
        }
    }
}

pub fn ssh_file_reader(path: &str) -> io::Result<Box<dyn BufRead>> {
    // Remove protocol from path
    let path = path.replace("ssh://", "");
    // Split the path into host and file
    let parts: Vec<&str> = path.split(':').collect();
    if parts.len() != 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid SSH path format. Expected ssh://host:path",
        ));
    }
    let host = parts[0];
    let path = parts[1];
    // Use SSH to read the file
    let command = if path.ends_with(".gz") {
        format!(
            "ssh {} 'if [ -f {} ]; then cat {}; else cat {}; fi 2>/dev/null'",
            host,
            path,
            path,
            path.trim_end_matches(".gz")
        )
    } else {
        format!("ssh {} cat {} 2>/dev/null", host, path)
    };

    let process = std::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("Failed to start SSH command: {}", e),
            )
        })?;

    let stdout = process
        .stdout
        .ok_or_else(|| io::Error::other("Failed to capture stdout"))?;
    let mut buffer = [0u8; 2];
    let mut stdout_reader = BufReader::new(stdout);
    match io::Read::read_exact(&mut stdout_reader, &mut buffer) {
        Ok(_) => {
            let is_gzipped = buffer == [0x1F, 0x8B];
            let stdout = io::Read::chain(std::io::Cursor::new(buffer), stdout_reader);
            if is_gzipped {
                Ok(Box::new(BufReader::new(GzDecoder::new(stdout))))
            } else {
                Ok(Box::new(BufReader::new(stdout)))
            }
        }
        Err(e) => Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("Failed to read from SSH output: {}", e),
        )),
    }
}

/// Return a BufRead object for a given file path.
/// If the path is a URL the file will be fetched.
pub fn file_reader(path: PathBuf) -> io::Result<Box<dyn BufRead>> {
    if path.to_string_lossy().starts_with("http") {
        return remote_file_reader(&path.to_string_lossy());
    } else if path.to_string_lossy().starts_with("ssh") {
        return ssh_file_reader(&path.to_string_lossy());
    }

    let path = expand_home(&path);
    let file = File::open(&path);

    if path.extension() == Some(OsStr::new("gz")) {
        match file {
            Ok(f) => {
                // Check gzip magic bytes
                let mut magic = [0u8; 2];
                let mut f_clone = f.try_clone()?;
                use std::io::Read;
                f_clone.read_exact(&mut magic)?;
                if magic != [0x1F, 0x8B] {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "File {} has .gz extension but is not a valid gzip file (magic bytes: {:x?})",
                            path.display(),
                            magic
                        ),
                    ));
                }
                // Re-open for actual reading
                let file = File::open(&path)?;
                Ok(Box::new(BufReader::new(MultiGzDecoder::new(file))))
            }
            Err(_) => {
                // Try unzipped file
                let mut unzipped_path = path.clone();
                unzipped_path.set_extension("");
                let file = File::open(&unzipped_path)?;
                Ok(Box::new(BufReader::new(file)))
            }
        }
    } else {
        let file = file?;
        Ok(Box::new(BufReader::new(file)))
    }
}

/// Return an empty Box<dyn BufRead>.
/// This is useful when we want to read from stdin.
pub fn get_empty_reader() -> Box<dyn BufRead> {
    Box::new(BufReader::new(io::empty()))
}

pub fn get_csv_reader_from_file_reader(
    file_reader: Box<dyn BufRead>,
    delimiter: u8,
    has_headers: bool,
    comment_char: Option<u8>,
    skip_lines: usize,
    flexible: bool,
) -> io::Result<csv::Reader<Box<dyn BufRead>>> {
    let mut file_reader = file_reader;
    for _ in 0..skip_lines {
        let mut line = String::new();
        file_reader.read_line(&mut line).unwrap();
    }

    Ok(csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(has_headers)
        .comment(comment_char)
        .flexible(flexible)
        .from_reader(file_reader))
}

/// Return a csv::Reader object for a given file path.
/// If the file path has a `.gz` extension, the file is decompressed on the fly.
pub fn get_csv_reader(
    file_path: &Option<PathBuf>,
    delimiter: u8,
    has_headers: bool,
    comment_char: Option<u8>,
    skip_lines: usize,
    flexible: bool,
) -> io::Result<csv::Reader<Box<dyn BufRead>>> {
    let file_reader = if let Some(file_path) = file_path {
        let file_path = expand_home(file_path);
        file_reader(file_path)?
    } else {
        get_empty_reader()
    };
    get_csv_reader_from_file_reader(
        file_reader,
        delimiter,
        has_headers,
        comment_char,
        skip_lines,
        flexible,
    )
}

pub fn write_list(entries: &HashSet<Vec<u8>>, file_path: &Option<PathBuf>) -> Result<()> {
    let mut writer = get_writer(file_path);
    for line in entries.iter() {
        writeln!(&mut writer, "{}", String::from_utf8(line.to_vec()).unwrap())?;
    }
    Ok(())
}

pub fn append_to_path(p: &PathBuf, s: &str) -> PathBuf {
    let mut p = p.clone().into_os_string();
    p.push(s);
    p.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_reader_reads_every_gzip_member() {
        let path = std::env::temp_dir().join("blobtk_multi_member_gzip_regression.bedGraph.gz");
        let mut bytes = Vec::new();
        for line in ["chr1\t0\t1000\t1\n", "chr2\t0\t1000\t2\n"] {
            let mut encoder = write::GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(line.as_bytes()).unwrap();
            bytes.extend(encoder.finish().unwrap());
        }
        std::fs::write(&path, bytes).unwrap();

        let mut contents = String::new();
        file_reader(path.clone())
            .unwrap()
            .read_to_string(&mut contents)
            .unwrap();
        std::fs::remove_file(&path).unwrap();

        assert_eq!(contents, "chr1\t0\t1000\t1\nchr2\t0\t1000\t2\n");
    }
}
