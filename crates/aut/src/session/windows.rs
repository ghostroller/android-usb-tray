use std::env;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::core::w;

pub(super) fn find_scrcpy(program: &Path) -> Option<PathBuf> {
    find_in_paths(program, registered_paths())
}

fn registered_paths() -> impl Iterator<Item = OsString> {
    [
        (
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        ),
        (HKEY_CURRENT_USER, w!("Environment")),
    ]
    .into_iter()
    .filter_map(|(root, key)| {
        // Allow the maximum Windows environment variable length plus a terminator.
        let mut buffer = vec![0u16; 32_768];
        let mut bytes = size_of_val(buffer.as_slice()) as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                key,
                w!("Path"),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0)?;
        Some(OsString::from_wide(&buffer[..end]))
    })
}

fn find_in_paths(program: &Path, paths: impl IntoIterator<Item = OsString>) -> Option<PathBuf> {
    // Explicit paths must never select a different copy of scrcpy.
    if program.file_name()? != program.as_os_str() {
        return None;
    }
    let mut name = program.as_os_str().to_owned();
    if !program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        name.push(".exe");
    }
    paths.into_iter().find_map(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(&name))
            .find(|candidate| candidate.is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_registered_directories_in_order_only_for_bare_names() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("投屏 工具");
        std::fs::create_dir(&first).unwrap();
        let exe = first.join("scrcpy.exe");
        std::fs::write(&exe, []).unwrap();
        std::fs::write(root.path().join("scrcpy.exe"), []).unwrap();
        let machine = env::join_paths([root.path().join("unrelated")]).unwrap();
        let user = env::join_paths([first.as_path(), root.path()]).unwrap();
        let find = |program: &Path| find_in_paths(program, [machine.clone(), user.clone()]);
        for name in ["scrcpy", "scrcpy.exe"] {
            assert_eq!(find(Path::new(name)).as_ref(), Some(&exe));
        }
        assert_eq!(find(Path::new(r".\scrcpy.exe")), None);
        assert_eq!(find(&exe), None);
        assert_eq!(find(Path::new("missing")), None);
    }
}
