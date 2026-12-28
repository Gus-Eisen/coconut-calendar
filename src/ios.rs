use std::{fs::File, os::fd::{FromRawFd, RawFd}};

mod invitation;
use invitation::Invitation;

/// Takes ownership of the coordinated, read-only descriptor. Returns the UTF-8 byte count,
/// or zero if the file cannot be previewed.
///
/// # Safety
/// The caller must transfer an open descriptor and provide capacity writable bytes at output.
#[unsafe(no_mangle)]
unsafe extern "C" fn coconut_invitation_preview(fd: RawFd, output: *mut u8, capacity: usize) -> usize {
    let file = unsafe { File::from_raw_fd(fd) };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) { return 0; }
    let Some(invitation) = Invitation::read(file) else { return 0; };
    let message = invitation.message();
    if message.len() > capacity { return 0; }
    unsafe { message.as_ptr().copy_to_nonoverlapping(output, message.len()); }
    message.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::IntoRawFd;

    #[test]
    fn previews_from_an_open_file_and_respects_output_capacity() {
        let mut buffer = [0; 2048];
        for capacity in [8, buffer.len()] {
            let file = File::open("src/ios/invitation/request.ics").unwrap();
            let count = unsafe {
                coconut_invitation_preview(file.into_raw_fd(), buffer.as_mut_ptr(), capacity)
            };
            if capacity == 8 {
                assert_eq!(count, 0);
                assert_eq!(buffer, [0; 2048]);
            } else {
                let preview = std::str::from_utf8(&buffer[..count]).unwrap();
                assert!(preview.contains("Organizer (unverified)\norganizer@example.invalid"));
                assert!(preview.contains("Jan 14, 2027 · 9:00 AM CST"));
            }
        }
    }
}
