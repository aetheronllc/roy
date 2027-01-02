#[cfg(test)]
pub(crate) mod tests;

use crate::Error;
use std::{ffi::CString, num::NonZeroU32, str::FromStr};

#[derive(Debug, Clone)]
pub struct BindDevice {
    #[allow(unused)]
    index: NonZeroU32,
    #[allow(unused)]
    name: CString,
}

impl BindDevice {
    #[cfg(not(windows))]
    pub fn new_from_name(name: &str) -> crate::Result<Self> {
        let name = CString::new(name).map_err(|_| Error::BindDeviceInvalid)?;

        let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
        let index = NonZeroU32::new(index)
            .ok_or_else(|| Error::BindDeviceInvalidError(std::io::Error::last_os_error()))?;
        Ok(Self { index, name })
    }

    // Roy: upstream has no Windows support. There the name is the one shown in the network
    // settings, such as "Ethernet".
    #[cfg(windows)]
    pub fn new_from_name(name: &str) -> crate::Result<Self> {
        use network_interface::NetworkInterfaceConfig;
        let index = network_interface::NetworkInterface::show()
            .ok()
            .and_then(|all| all.into_iter().find(|i| i.name == name))
            .and_then(|i| NonZeroU32::new(i.index))
            .ok_or(Error::BindDeviceInvalid)?;
        let name = CString::new(name).map_err(|_| Error::BindDeviceInvalid)?;
        Ok(Self { index, name })
    }

    pub fn index(&self) -> NonZeroU32 {
        self.index
    }

    pub fn name(&self) -> &str {
        // We constructed from a string so this can't fail
        unsafe { std::str::from_utf8_unchecked(self.name.to_bytes()) }
    }

    #[cfg(target_os = "macos")]
    pub fn bind_sref(&self, sref: &socket2::Socket, is_v6: bool) -> crate::Result<()> {
        if is_v6 {
            sref.bind_device_by_index_v6(Some(self.index))
                .map_err(Error::BindDeviceSetDeviceError)
        } else {
            sref.bind_device_by_index_v4(Some(self.index))
                .map_err(Error::BindDeviceSetDeviceError)
        }
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    pub fn bind_sref(&self, sref: &socket2::Socket, _is_v6: bool) -> crate::Result<()> {
        let name = self.name.as_bytes_with_nul();
        sref.bind_device(Some(name))
            .map_err(Error::BindDeviceSetDeviceError)
    }

    // Roy: everything the socket sends leaves through this interface or not at all.
    #[cfg(windows)]
    pub fn bind_sref(&self, sref: &socket2::Socket, is_v6: bool) -> crate::Result<()> {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock;
        let (level, option, index) = if is_v6 {
            let index = self.index.get();
            (WinSock::IPPROTO_IPV6, WinSock::IPV6_UNICAST_IF, index)
        } else {
            // For IPv4, and only there, the index goes in network byte order.
            let index = self.index.get().to_be();
            (WinSock::IPPROTO_IP, WinSock::IP_UNICAST_IF, index)
        };
        // SAFETY: the socket is open for as long as `sref` lives, and the option is a DWORD.
        let r = unsafe {
            WinSock::setsockopt(
                sref.as_raw_socket() as WinSock::SOCKET,
                level,
                option,
                (&raw const index).cast(),
                size_of::<u32>() as i32,
            )
        };
        if r != 0 {
            let e = unsafe { WinSock::WSAGetLastError() };
            return Err(Error::BindDeviceSetDeviceError(
                std::io::Error::from_raw_os_error(e),
            ));
        }
        Ok(())
    }
}

impl FromStr for BindDevice {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new_from_name(s)
    }
}
