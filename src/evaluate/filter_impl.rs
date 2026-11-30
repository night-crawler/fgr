use std::fs::OpenOptions;
use std::io::{BufRead as _, BufReader, Read as _};
use std::os::unix::prelude::PermissionsExt as _;

use timeout_readwrite::TimeoutReader;

use crate::Evaluate;
use crate::errors::GenericError;
use crate::parse::comparison::Comparison;
use crate::parse::file_type::FileType;
use crate::parse::filter::Filter;
use crate::walk::entry_type::EntryType;
use crate::walk::traits::DirEntryWrapperExt;

impl<E: DirEntryWrapperExt> Evaluate<E> for Filter {
    fn evaluate(&self, entry: &E) -> Result<bool, GenericError> {
        match self {
            Self::Size { value, comparison } => {
                if entry.get_entry_type() != EntryType::File {
                    return Err(GenericError::NotAFile(entry.get_path().to_path_buf()));
                }
                Ok(comparison.evaluate(&entry.get_size(), value))
            }
            Self::Depth { value, comparison } => {
                Ok(comparison.evaluate(&entry.get_depth(), value))
            }
            Self::Type { value, comparison } => {
                if entry.get_entry_type() != EntryType::File {
                    return Ok(false);
                }

                let file = OpenOptions::new().read(true).open(entry.get_path())?;
                let mut reader =
                    TimeoutReader::new(file, std::time::Duration::from_secs(1));
                let mut buf = [0; 8192];
                let len =
                    usize::try_from(entry.get_size()).unwrap_or(buf.len()).min(buf.len());
                let buf = &mut buf[..len];
                reader.read_exact(buf)?;

                let file_type: FileType = if let Some(file_type) = infer::get(buf) {
                    file_type.matcher_type()
                } else {
                    return Ok(false);
                }
                .into();

                let mut result = &file_type == value;
                if comparison != &Comparison::Eq {
                    result = !result;
                }

                Ok(result)
            }
            Self::AccessTime { value, comparison } => {
                Ok(comparison.evaluate(&entry.get_atime()?, value.cutoff()))
            }
            Self::ModificationTime { value, comparison } => {
                Ok(comparison.evaluate(&entry.get_mtime()?, value.cutoff()))
            }
            Self::Name { value, comparison } => {
                let is_match = value.is_match(entry.get_name().to_string_lossy());

                Ok(comparison.evaluate(&is_match, &true))
            }
            Self::Extension { value, comparison } => {
                if let Some(extension) = entry.get_path().extension() {
                    Ok(comparison
                        .evaluate(&value.is_match(extension.to_string_lossy()), &true))
                } else {
                    Ok(comparison.evaluate(&false, &true))
                }
            }
            Self::Contains { value, comparison } => {
                if entry.get_entry_type() != EntryType::File {
                    return Ok(false);
                }

                let path = entry.get_path();

                // skip pagemap because OOM Killer will NOT end our misery
                if path.starts_with("/proc") && path.ends_with("pagemap") {
                    return Ok(false);
                }

                let file = OpenOptions::new().read(true).open(path)?;
                let reader = TimeoutReader::new(file, std::time::Duration::from_secs(1));
                let reader = BufReader::new(reader);

                for line in reader.lines() {
                    match line {
                        Ok(line) if value.is_match(&line) => {
                            return Ok(comparison.evaluate(&true, &true));
                        }
                        Err(err) => {
                            return Err(err.into());
                        }
                        _ => continue,
                    }
                }
                Ok(comparison.evaluate(&false, &true))
            }
            Self::User { value, comparison } => {
                Ok(comparison.evaluate(&entry.get_user_id()?, value))
            }
            Self::Group { value, comparison } => {
                Ok(comparison.evaluate(&entry.get_group_id()?, value))
            }
            Self::Permissions { value, comparison } => {
                let mode = value.mode();
                let mask = u32::MAX.unbounded_shr(mode.leading_zeros());

                let file_permissions = entry.get_permissions()?;
                Ok(comparison.evaluate(&(file_permissions.mode() & mask), &mode))
            }

            #[cfg(test)]
            Self::Bool { value, comparison } => Ok(comparison.evaluate(&true, value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::io::Write as _;
    #[cfg(target_os = "linux")]
    use std::os::linux::fs::MetadataExt as _;

    #[cfg(target_os = "macos")]
    use std::os::macos::fs::MetadataExt as _;

    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;

    use chrono::Duration;

    use crate::Evaluate as _;
    use crate::parse::comparison::Comparison;
    use crate::parse::file_type::FileType;
    use crate::parse::filter::{Filter, RelativeTime};
    use crate::test_utils::DirEntryMock;
    use crate::walk::entry_type::EntryType;

    #[test]
    fn name() {
        let glob = globset::Glob::new("sample").unwrap();
        let filter =
            Filter::Name { comparison: Comparison::Eq, value: glob.try_into().unwrap() };

        let mut entry = DirEntryMock::default().set_file("sample".into());

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());

        entry.file = PathBuf::from("a").into();
        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn size() {
        let filter = Filter::Size { value: 100, comparison: Comparison::Lte };
        let mut entry =
            DirEntryMock::default().set_size(110).set_entry_type(EntryType::File);

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(!result.unwrap());

        entry = entry.set_size(100);
        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());

        entry = entry.set_entry_type(EntryType::Unknown).set_file("sample".into());
        let result = filter.evaluate(&entry);
        assert!(result.is_err());
    }

    #[test]
    fn depth() {
        let filter = Filter::Depth { value: 100, comparison: Comparison::Neq };
        let mut entry = DirEntryMock::default().set_depth(101);

        assert!(filter.evaluate(&entry).is_ok());
        assert!(filter.evaluate(&entry).unwrap());

        entry = entry.set_depth(100);
        assert!(filter.evaluate(&entry).is_ok());
        assert!(!filter.evaluate(&entry).unwrap());
    }

    #[test]
    fn file_type() {
        let filter = Filter::Type { value: FileType::Text, comparison: Comparison::Eq };
        let mut entry = DirEntryMock::default()
            .set_file("sample".into())
            .set_entry_type(EntryType::File);

        let result = filter.evaluate(&entry);
        assert!(result.is_err());

        let mut file = tempfile::NamedTempFile::new().unwrap();
        let contents = "<html>";
        write!(file, "{contents}").unwrap();
        file.flush().unwrap();
        entry = entry
            .set_file(file.path().into())
            .set_size(contents.len().try_into().unwrap());

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn time() {
        let now = RelativeTime::from_now(Duration::zero()).unwrap();
        let entry =
            DirEntryMock::default().set_atime(*now.cutoff()).set_mtime(*now.cutoff());

        for (offset, expected) in [(-1, false), (0, true), (1, true)] {
            let value = RelativeTime::from_now(Duration::seconds(offset)).unwrap();
            for filter in [
                Filter::AccessTime { value: value.clone(), comparison: Comparison::Lte },
                Filter::ModificationTime { value, comparison: Comparison::Lte },
            ] {
                assert_eq!(filter.evaluate(&entry).unwrap(), expected, "{filter}");
            }
        }
    }

    #[test]
    fn extension() {
        let filter = Filter::Extension {
            value: globset::Glob::new("txt").unwrap().try_into().unwrap(),
            comparison: Comparison::Eq,
        };
        let mut entry = DirEntryMock::default().set_file("long_sample_long.txt".into());

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());

        entry = entry.set_file("sample".into());
        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn contains() {
        let filter = Filter::Contains {
            value: globset::Glob::new("*amp*").unwrap().try_into().unwrap(),
            comparison: Comparison::Eq,
        };
        let mut file = tempfile::NamedTempFile::new().unwrap();

        let entry = DirEntryMock::default()
            .set_file(file.path().to_path_buf())
            .set_entry_type(EntryType::File);

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(!result.unwrap());

        write!(file, "sample").unwrap();
        file.flush().unwrap();
        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn user() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let uid = file.as_file().metadata().unwrap().st_uid();

        let filter = Filter::User { value: uid, comparison: Comparison::Eq };
        let entry = DirEntryMock::default().set_user_id(uid);

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn group() {
        let filter = Filter::Group { value: 42, comparison: Comparison::Eq };
        let entry = DirEntryMock::default().set_group_id(42).set_user_id(1000);

        let result = filter.evaluate(&entry);
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn permissions() {
        let permissions = Permissions::from_mode(0o104755);
        let entry = DirEntryMock::default().set_permissions(permissions);
        let cases = [(0, true), (0o755, true), (0o4755, true), (0o6755, false)];
        for (mode, expected) in cases {
            let filter = Filter::Permissions {
                value: Permissions::from_mode(mode),
                comparison: Comparison::Eq,
            };
            assert_eq!(filter.evaluate(&entry).unwrap(), expected);
        }
    }

    #[test]
    fn boolean_filter() {
        let filter = Filter::Bool { value: true, comparison: Comparison::Eq };

        // does not depend on entry values
        let result = filter.evaluate(&DirEntryMock::default());
        assert!(result.is_ok());
        assert!(result.unwrap());
    }
}
