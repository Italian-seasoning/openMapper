//! On Windows even probing an unused driver can terminate the process. Only
//! initialize one API per attempt. Keep a small journal across native crashes.
use super::Api;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::Path;
use wgpu::Backends;

type Attempt = (Backends, bool);
const OPTIONS: [Attempt; 4] = [
    (Backends::DX12, false),
    (Backends::VULKAN, false),
    (Backends::GL, false),
    (Backends::DX12, true),
];

pub(super) struct Record {
    file: File,
    state: String,
}

impl Record {
    pub(super) fn open(path: &Path) -> Option<Self> {
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .ok()?;
        // A second window must not interpret a running startup as a crash.
        file.try_lock().ok()?;
        let mut state = String::new();
        (&mut file).take(128).read_to_string(&mut state).ok()?;
        Some(Self { file, state })
    }

    fn save(&mut self) {
        let mut write = || -> std::io::Result<()> {
            self.file.rewind()?;
            self.file.write_all(self.state.as_bytes())?;
            self.file.set_len(self.state.len() as u64)
        };
        if let Err(e) = write() {
            log::warn!("cannot record graphics startup: {e}");
        }
    }

    pub(super) fn begin(&mut self, api: Api, attempt: Attempt) {
        if let Some(i) = OPTIONS.iter().position(|&a| a == attempt) {
            self.state = format!("pending {} {i}", api.label());
            self.save();
        }
    }

    pub(super) fn success(mut self) {
        self.state = self.state.replacen("pending ", "ready ", 1);
        self.save();
    }
}

pub(super) fn order(api: Api, record: Option<&Record>) -> Vec<Attempt> {
    let mut list = OPTIONS.to_vec();
    if let Some(i) = list.iter().position(|a| Some(a.0) == api.backends()) {
        list[..=i].rotate_right(1);
    }
    if let Some((state, rest)) = record.and_then(|r| r.state.split_once(' '))
        && let Some((label, index)) = rest.rsplit_once(' ')
        && label == api.label()
        && let Ok(index) = index.parse::<usize>()
        && let Some(previous) = OPTIONS.get(index)
        && let Some(i) = list.iter().position(|a| a == previous)
    {
        match state {
            "pending" => {
                log::warn!(
                    "last graphics startup did not finish on {previous:?}, changing backend"
                );
                list.rotate_left(i + 1);
            }
            "ready" => list[..=i].rotate_right(1),
            _ => {}
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_recovers_after_a_driver_exit_and_remembers_a_working_api() {
        let path = std::env::temp_dir().join(format!("om-graphics-{}", std::process::id()));
        let mut record = Record::open(&path).unwrap();
        assert_eq!(order(Api::Auto, None), OPTIONS);
        assert_eq!(order(Api::Gl, None)[0], OPTIONS[2]);
        record.begin(Api::Auto, OPTIONS[0]);
        drop(record);
        let mut record = Record::open(&path).unwrap();
        assert_eq!(order(Api::Auto, Some(&record))[0], OPTIONS[1]);
        record.begin(Api::Auto, OPTIONS[1]);
        record.success();
        let record = Record::open(&path).unwrap();
        assert_eq!(order(Api::Auto, Some(&record))[0], OPTIONS[1]);
        assert_eq!(order(Api::Dx12, Some(&record))[0], OPTIONS[0]);
        drop(record);
        std::fs::remove_file(path).unwrap();
    }
}
