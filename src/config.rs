use std::io;
use std::path::{Path, PathBuf};

use clap::Parser;
use ignore::{WalkBuilder, WalkParallel};

use crate::evaluate::execution_manager::ExecutionManager;
use crate::{GenericError, parse};

#[derive(Parser, Debug)]
#[command(
    author,
    version,
    about,
    long_about = r###"fgr: find & grep program.

You can build complex query expressions in the form of:
    (FILTER1 op FILTER2) or FILTER3

FILTER syntax is:
    NAME eq_op VALUE

NAME can be any of: name, extension, mtime, atime, size, contains, depth, permissions, group, user, type.
NAME supports aliases. Run fgr with --syntax to get more information.
VALUE can be a number, a number with a qualifier (Mb, hour), or a PATTERN.
PATTERN can be either a glob (sample*) or regex: r"sample.+" or r'sample.+'.
PATTERN can be either a plain expression (*glob*) or it can be wtapped in quotes: ('*glob') or ("*glob*").

Examples:
    Find all files with name equal to 'sample' under the current directory:
    fgr -e name=sample

    Find files containing 's' in name and 777 permissions:
    fgr /home /bin -e 'name=*s* and perm=777'

    # Find files with name containing SAMPLE:
    fgr /home -e 'name="*SAMPLE*"'

    # Find files with name containing SAMPLE ignore case:
    fgr /home -e 'name=i"*SAMPLE*"'

    # Find files with name containing SAMPLE (regex):
    fgr /home -e 'name=r".+SAMPLE.+"'

    # Find files with name containing SAMPLE ignore case (regex):
    fgr /home -e 'name=ri".+SAMPLE.+"'

    Find files under the /bin directory not owned by root:
    fgr /bin -e 'user > 0'

    Find files under the /bin directory having suid bit (but not limited to):
    fgr /bin -e 'perms>4000'

    Find recently accessed files (but not in future):
    fgr /home -e 'atime > now - 1h and atime < now'

    Find stuff in files:
    fgr /home -e 'type=text and contains=*stuff*'

    Other examples:
    fgr /home /bin -e 'name=*s* and perm=777 or (name=*rs and contains=r".+user.is_birthday.*")'
    fgr /home /bin -e 'name=*s* and perm=777 or (name=*rs and contains=*birth*)'
    fgr /home /bin -e 'ext=so and mtime >= now - 1d'
    fgr /home -e 'size>=1Mb and name != *.rs and type=vid'
"###
)]
pub struct Args {
    /// A list of directories where to search
    start_dirs: Vec<PathBuf>,

    /// Expression to evaluate on each file
    #[arg(short)]
    expression: String,

    /// Print expression tree graphviz schema and exit
    #[arg(short = 'q', long, default_value_t = false)]
    print_expression_tree: bool,

    #[arg(short, long, default_value_t = num_cpus::get())]
    threads: usize,

    /// Equivalent to -print0 in find
    #[arg(short = 'p')]
    print0: bool,

    /// Enable all standard filters (all filters below)
    #[arg(short, long, default_value_t = false)]
    all: bool,

    /// Ignore hidden files
    #[arg(long)]
    ignore_hidden: Option<bool>,

    /// Read ignore files from parent directories
    #[arg(long)]
    read_parents: Option<bool>,

    /// Read ignore files from parent directories
    #[arg(long)]
    read_ignore: Option<bool>,

    /// Read .gitignore
    #[arg(long)]
    read_git_ignore: Option<bool>,

    /// Read a global gitignore file
    #[arg(long)]
    read_git_global: Option<bool>,

    /// Read .git/info/exclude
    #[arg(long)]
    read_git_exclude: Option<bool>,

    /// Same filesystem
    #[arg(long)]
    same_filesystem: Option<bool>,
}

pub struct Config {
    pub execution_manager: ExecutionManager,
    /// No traversal is needed when printing the expression tree.
    pub walk: Option<WalkParallel>,
    pub print0: bool,
}

impl Config {
    pub fn build() -> Result<Self, GenericError> {
        Self::from_args(&Args::parse())
    }

    fn from_args(args: &Args) -> Result<Self, GenericError> {
        let execution_manager = ExecutionManager::new(parse::query(&args.expression)?);
        let walk = if args.print_expression_tree { None } else { Some(args.walk()?) };
        Ok(Self { execution_manager, walk, print0: args.print0 })
    }
}

impl Args {
    fn walk(&self) -> io::Result<WalkParallel> {
        for path in &self.start_dirs {
            if path != Path::new("-") {
                path.symlink_metadata().map_err(|error| {
                    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
                })?;
            }
        }

        let mut dirs = self.start_dirs.iter();
        let mut builder = match dirs.next() {
            Some(first) => WalkBuilder::new(first),
            None => WalkBuilder::new(std::env::current_dir()?),
        };
        for dir in dirs {
            builder.add(dir);
        }
        builder.standard_filters(self.all).threads(self.threads);
        self.ignore_hidden.map(|yes| builder.hidden(yes));
        self.read_parents.map(|yes| builder.parents(yes));
        self.read_ignore.map(|yes| builder.ignore(yes));
        self.read_git_ignore.map(|yes| builder.git_ignore(yes));
        self.read_git_global.map(|yes| builder.git_global(yes));
        self.read_git_exclude.map(|yes| builder.git_exclude(yes));
        self.same_filesystem.map(|yes| builder.same_file_system(yes));
        Ok(builder.build_parallel())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn visits_each_explicit_root() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("file");
        let link = temp.path().join("link");
        let dir = temp.path().join("dir");
        std::fs::write(&file, [])?;
        std::os::unix::fs::symlink(&file, &link)?;
        std::fs::create_dir(&dir)?;
        let mut args = Args::try_parse_from(["fgr", "-t", "0", "-e", "depth=0"])?;
        args.start_dirs = vec![dir, file, link, "-".into()];
        let seen = AtomicUsize::new(0);
        args.walk()?.run(|| {
            Box::new(|entry| {
                assert!(entry.is_ok());
                seen.fetch_add(1, Ordering::Relaxed);
                ignore::WalkState::Continue
            })
        });
        assert_eq!(seen.into_inner(), args.start_dirs.len());
        Ok(())
    }

    #[test]
    fn only_searches_require_existing_roots() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let mut args = Args::try_parse_from(["fgr", "-e", "depth=0"])?;
        args.start_dirs = vec![temp.path().to_owned(), temp.path().join("missing")];
        assert!(matches!(
            Config::from_args(&args),
            Err(GenericError::IoError(error)) if error.kind() == io::ErrorKind::NotFound
        ));
        args.print_expression_tree = true;
        assert!(Config::from_args(&args)?.walk.is_none());
        Ok(())
    }
}
