use anyhow::{ensure, Result};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    ptr,
    time::Duration,
};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use uuid::Uuid;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{LocalFree, ERROR_PIPE_BUSY},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
    },
};

pub(super) fn check_directory(directory: &Path) -> Result<()> {
    ensure!(
        directory.symlink_metadata()?.is_dir(),
        "invalid Mitos listener directory"
    );
    Ok(())
}

pub(super) struct Listener {
    name: String,
    next: NamedPipeServer,
}

fn pipe_name(id: Uuid) -> String {
    format!(r"\\.\pipe\mitos-{id}")
}

impl Listener {
    pub(super) fn bind(path: &Path) -> Result<Self> {
        // Publish the identifier in the user's cache only after claiming the
        // first instance. A stale record can never select an arbitrary path.
        let id = Uuid::new_v4();
        let name = pipe_name(id);
        let next = create(&name, true)?;
        if let Ok(metadata) = path.symlink_metadata() {
            ensure!(
                metadata.is_file() && metadata.len() == 16,
                "invalid listener record at {}",
                path.display()
            );
            fs::remove_file(path)?;
        }
        fs::File::create_new(path)?.write_all(id.as_bytes())?;
        Ok(Self { name, next })
    }

    pub(super) async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        self.next.connect().await?;
        let next = create(&self.name, false)?;
        Ok(std::mem::replace(&mut self.next, next))
    }
}

fn create(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let mut descriptor = ptr::null_mut();
    // SAFETY: the string is terminated and the output pointer lives through
    // conversion. Grant access only to the owner, even on a shared machine.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;;GA;;;OW)"),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: the attributes and descriptor remain valid during CreateNamedPipe.
    // The returned handle owns its security information.
    unsafe {
        let pipe = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, ptr::from_mut(&mut attributes).cast());
        LocalFree(descriptor);
        pipe
    }
}

pub(super) async fn connect(path: &Path) -> Result<NamedPipeClient> {
    check_directory(path.parent().unwrap())?;
    ensure!(
        path.symlink_metadata()?.len() == 16,
        "invalid listener record"
    );
    let name = pipe_name(Uuid::from_slice(&fs::read(path)?)?);
    loop {
        match ClientOptions::new().open(&name) {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            result => return Ok(result?),
        }
    }
}
