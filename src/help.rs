//! Help and version text (ports of `src/main/help.c` and `version.c`).

pub const VERSION: &str = "1.6.6";
const PROGRAM_NAME: &str = "pv";
const BUG_REPORTS_TO: &str = "pv@ivarch.com";
const PROJECT_HOMEPAGE: &str = "https://www.ivarch.com/programs/pv.shtml";
const COPYRIGHT_YEAR: &str = "2015";
const COPYRIGHT_HOLDER: &str = "Andrew Wood";

struct OptDesc {
    optshort: &'static str,
    optlong: &'static str,
    param: &'static str,
    description: &'static str,
}

/// Print command-line help to stdout (`display_help`).
pub fn display_help() {
    // A blank optshort with description "" marks a group separator (printed as
    // a blank line). Empty description means "no description".
    let optlist: &[OptDesc] = &[
        d("-p", "--progress", "", "show progress bar"),
        d("-t", "--timer", "", "show elapsed time"),
        d("-e", "--eta", "", "show estimated time of arrival (completion)"),
        d(
            "-I",
            "--fineta",
            "",
            "show absolute estimated time of arrival (completion)",
        ),
        d("-r", "--rate", "", "show data transfer rate counter"),
        d(
            "-a",
            "--average-rate",
            "",
            "show data transfer average rate counter",
        ),
        d("-b", "--bytes", "", "show number of bytes transferred"),
        d(
            "-T",
            "--buffer-percent",
            "",
            "show percentage of transfer buffer in use",
        ),
        d("-A", "--last-written", "NUM", "show NUM bytes last written"),
        d("-F", "--format", "FORMAT", "set output format to FORMAT"),
        d(
            "-n",
            "--numeric",
            "",
            "output percentages, not visual information",
        ),
        d(
            "-q",
            "--quiet",
            "",
            "do not output any transfer information at all",
        ),
        sep(),
        d(
            "-W",
            "--wait",
            "",
            "display nothing until first byte transferred",
        ),
        d(
            "-D",
            "--delay-start",
            "SEC",
            "display nothing until SEC seconds have passed",
        ),
        d("-s", "--size", "SIZE", "set estimated data size to SIZE bytes"),
        d("-l", "--line-mode", "", "count lines instead of bytes"),
        d("-0", "--null", "", "lines are null-terminated"),
        d("-i", "--interval", "SEC", "update every SEC seconds"),
        d(
            "-w",
            "--width",
            "WIDTH",
            "assume terminal is WIDTH characters wide",
        ),
        d(
            "-H",
            "--height",
            "HEIGHT",
            "assume terminal is HEIGHT rows high",
        ),
        d("-N", "--name", "NAME", "prefix visual information with NAME"),
        d(
            "-f",
            "--force",
            "",
            "output even if standard error is not a terminal",
        ),
        d(
            "-c",
            "--cursor",
            "",
            "use cursor positioning escape sequences",
        ),
        sep(),
        d(
            "-L",
            "--rate-limit",
            "RATE",
            "limit transfer to RATE bytes per second",
        ),
        d("-B", "--buffer-size", "BYTES", "use a buffer size of BYTES"),
        d(
            "-C",
            "--no-splice",
            "",
            "never use splice(), always use read/write",
        ),
        d("-E", "--skip-errors", "", "skip read errors in input"),
        d(
            "-S",
            "--stop-at-size",
            "",
            "stop after --size bytes have been transferred",
        ),
        // Note: -R/--remote (IPC remote control) is not supported by this
        // port, so it is intentionally omitted from the help output. Tests
        // that require remote control detect its absence and skip.
        sep(),
        d("-P", "--pidfile", "FILE", "save process ID in FILE"),
        sep(),
        d(
            "-d",
            "--watchfd",
            "PID[:FD]",
            "watch file FD opened by process PID",
        ),
        sep(),
        d("-h", "--help", "", "show this help and exit"),
        d("-V", "--version", "", "show version information and exit"),
    ];

    let tw = 77;

    println!("Usage: {} [OPTION] [FILE]...", PROGRAM_NAME);
    println!(
        "\n{}\n",
        "Concatenate FILE(s), or standard input, to standard output,\nwith monitoring."
    );

    // Compute column 1 width.
    let mut col1max = 0;
    for o in optlist {
        if o.optshort.is_empty() {
            continue;
        }
        let mut width = 2 + o.optshort.len();
        if !o.optlong.is_empty() {
            width += 2 + o.optlong.len();
        }
        if !o.param.is_empty() {
            width += 1 + o.param.len();
        }
        if width > col1max {
            col1max = width;
        }
    }
    col1max += 1;

    for o in optlist {
        if o.optshort.is_empty() {
            println!();
            continue;
        }

        let optbuf = format!(
            "{}{}{}{}{}",
            o.optshort,
            if o.optlong.is_empty() { "" } else { ", " },
            o.optlong,
            if o.param.is_empty() { "" } else { " " },
            o.param
        );

        print!("  {:<width$} ", optbuf, width = col1max - 2);

        if o.description.is_empty() {
            println!();
            continue;
        }

        // Word-wrap the description.
        let mut start = o.description;
        while start.len() > tw - col1max {
            let mut end = tw - col1max;
            let bytes = start.as_bytes();
            while end > 0 && bytes[end] != b' ' {
                end -= 1;
            }
            if end == 0 {
                end = tw - col1max;
            } else {
                end += 1;
            }
            println!("{}\n{:width$} ", &start[..end], "", width = col1max);
            start = &start[end..];
        }
        println!("{}", start);
    }

    println!();
    println!("Please report any bugs to {}.", BUG_REPORTS_TO);
}

/// Print version information to stdout (`display_version`).
pub fn display_version() {
    println!(
        "{} {} - Copyright {} {}",
        PROGRAM_NAME, VERSION, COPYRIGHT_YEAR, COPYRIGHT_HOLDER
    );
    println!();
    println!("Web site: {}", PROJECT_HOMEPAGE);
    println!();
    println!(
        "{}",
        "This program is free software, and is being distributed \
under the\nterms of the Artistic License 2.0."
    );
    println!();
    println!(
        "{}",
        "This program is distributed in the hope that it will be useful,\n\
but WITHOUT ANY WARRANTY; without even the implied warranty of\n\
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE."
    );
    println!();
}

const fn d(
    optshort: &'static str,
    optlong: &'static str,
    param: &'static str,
    description: &'static str,
) -> OptDesc {
    OptDesc {
        optshort,
        optlong,
        param,
        description,
    }
}

const fn sep() -> OptDesc {
    OptDesc {
        optshort: "",
        optlong: "",
        param: "",
        description: "",
    }
}
