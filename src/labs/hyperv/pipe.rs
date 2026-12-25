//! The serial port of a machine of Hyper-V, which is a pipe with its name.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Pipes::PeekNamedPipe;

const PAUSE: Duration = Duration::from_millis(5);

pub struct Pipe {
    file: File,
    /// Longest silence.
    wait: Duration,
}

impl Pipe {
    pub fn open(machine: &str, wait: Duration) -> io::Result<Self> {
        let file = File::options()
            .read(true)
            .write(true)
            // Whoever is at the other end can know who opens it, but not act as them.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(format!(r"\\.\pipe\{machine}"))?;
        Ok(Pipe { file, wait })
    }

    /// How much has arrived that has not been read.
    fn arrived(&self) -> io::Result<u32> {
        let mut size = 0;
        // SAFETY: the pipe is open while this exists, and Windows only writes the number.
        let done = unsafe {
            PeekNamedPipe(
                self.file.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
            )
        };
        match done {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(size),
        }
    }
}

impl Read for Pipe {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        // A read that waits would not let anything be written meanwhile.
        let start = Instant::now();
        loop {
            match self.arrived() {
                Ok(0) if start.elapsed() >= self.wait => return Err(io::ErrorKind::TimedOut.into()),
                Ok(0) => thread::sleep(PAUSE),
                Ok(_) => return self.file.read(target),
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(0),
                Err(error) => return Err(error),
            }
        }
    }
}

impl Write for Pipe {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.file.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
