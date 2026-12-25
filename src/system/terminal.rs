//! The terminal of the learner, given whole to a machine: each key goes as it is, also the ones with
//! which a program would be stopped. It is as before when this is dropped.

use std::fs::File;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

pub struct Terminal {
    /// What is written, as it arrives. It ends when nobody can write anymore.
    pub keys: Receiver<Vec<u8>>,
    output: File,
    mode: Option<system::Mode>,
    /// It is a window that nobody else is using, and closes with this program.
    pub is_own: bool,
}

impl Terminal {
    pub fn open() -> io::Result<Self> {
        let (mut input, output, is_own) = system::open()?;
        let mode = system::Mode::take(&input, &output);
        let (sender, keys) = channel();
        thread::spawn(move || {
            let mut chunk = [0; 1024];
            while let Ok(size @ 1..) = input.read(&mut chunk) {
                if sender.send(chunk[..size].to_vec()).is_err() {
                    break;
                }
            }
        });
        Ok(Terminal {
            keys,
            output,
            mode,
            is_own,
        })
    }

    pub fn show(&mut self, content: &[u8]) -> io::Result<()> {
        self.output.write_all(content)?;
        self.output.flush()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(mode) = &self.mode {
            mode.give_back();
        }
    }
}

#[cfg(unix)]
mod system {
    use std::fs::File;
    use std::os::fd::{AsFd, AsRawFd};
    use std::{io, mem};

    pub fn open() -> io::Result<(File, File, bool)> {
        let input = io::stdin().as_fd().try_clone_to_owned()?;
        let output = io::stdout().as_fd().try_clone_to_owned()?;
        Ok((input.into(), output.into(), false))
    }

    /// How the terminal was before.
    pub struct Mode {
        terminal: File,
        before: libc::termios,
    }

    impl Mode {
        /// Nothing, if what is read is not a terminal.
        pub fn take(input: &File, _: &File) -> Option<Self> {
            let terminal = input.try_clone().ok()?;
            // SAFETY: the terminal is open, and both structures are local.
            unsafe {
                let mut before: libc::termios = mem::zeroed();
                if libc::tcgetattr(terminal.as_raw_fd(), &mut before) != 0 {
                    return None;
                }
                let mut raw = before;
                libc::cfmakeraw(&mut raw);
                libc::tcsetattr(terminal.as_raw_fd(), libc::TCSANOW, &raw);
                Some(Mode { terminal, before })
            }
        }

        pub fn give_back(&self) {
            // SAFETY: the same.
            unsafe {
                libc::tcsetattr(self.terminal.as_raw_fd(), libc::TCSANOW, &self.before);
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::{AsHandle, AsRawHandle};

    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    use windows_sys::Win32::System::Console::{
        AllocConsole, CONSOLE_MODE, DISABLE_NEWLINE_AUTO_RETURN, ENABLE_PROCESSED_OUTPUT,
        ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
        SetConsoleCP, SetConsoleMode, SetConsoleOutputCP,
    };

    const UTF_8: u32 = 65001;

    /// The program has no window of its own, and the terminal from which it is started does not wait for
    /// it, so it opens another one.
    pub fn open() -> io::Result<(File, File, bool)> {
        let stdin = io::stdin();
        // SAFETY: they only look at a handle of this process, and ask for a window.
        let is_own = unsafe {
            if GetFileType(stdin.as_raw_handle()) == FILE_TYPE_PIPE {
                let input = stdin.as_handle().try_clone_to_owned()?;
                let output = io::stdout().as_handle().try_clone_to_owned()?;
                return Ok((input.into(), output.into(), false));
            }
            AllocConsole() != 0
        };
        let file = |name: &str| File::options().read(true).write(true).open(name);
        Ok((file("CONIN$")?, file("CONOUT$")?, is_own))
    }

    /// How the terminal was before.
    pub struct Mode {
        input: (File, CONSOLE_MODE),
        output: (File, CONSOLE_MODE),
    }

    impl Mode {
        /// Nothing, if what is read is not a terminal.
        pub fn take(input: &File, output: &File) -> Option<Self> {
            let read = |file: &File| {
                let mut mode = 0;
                // SAFETY: the file is open, and Windows only writes the number.
                let done = unsafe { GetConsoleMode(file.as_raw_handle(), &mut mode) };
                (done != 0).then_some(mode)
            };
            let before = Mode {
                input: (input.try_clone().ok()?, read(input)?),
                output: (output.try_clone().ok()?, read(output)?),
            };
            let shown = ENABLE_PROCESSED_OUTPUT
                | ENABLE_VIRTUAL_TERMINAL_PROCESSING
                | DISABLE_NEWLINE_AUTO_RETURN;
            // SAFETY: both files are open.
            unsafe {
                SetConsoleCP(UTF_8);
                SetConsoleOutputCP(UTF_8);
                SetConsoleMode(input.as_raw_handle(), ENABLE_VIRTUAL_TERMINAL_INPUT);
                SetConsoleMode(output.as_raw_handle(), shown);
            }
            Some(before)
        }

        pub fn give_back(&self) {
            for (file, mode) in [&self.input, &self.output] {
                // SAFETY: both files are open.
                unsafe {
                    SetConsoleMode(file.as_raw_handle(), *mode);
                }
            }
        }
    }
}
