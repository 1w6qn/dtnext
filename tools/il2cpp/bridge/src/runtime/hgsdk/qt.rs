//! Qt 5.15 MSVC x64 value ABI. Resolve named exports, never fixed RVAs.
//! All reads/calls occur on the Qt operation's own thread. Owned return values
//! are destroyed with the matching Qt exports; response reads use peek.
use anyhow::{bail, Context, Result};
use std::cell::UnsafeCell;
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicI32, Ordering};
pub type Ptr = *mut c_void;
#[derive(Debug)]
pub(super) struct ModulesNotLoaded;
impl std::fmt::Display for ModulesNotLoaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HGSDK Qt modules are not loaded")
    }
}
impl std::error::Error for ModulesNotLoaded {}
#[repr(C, align(8))]
pub struct Value(UnsafeCell<[usize; 4]>);
impl Value {
    pub fn new() -> Self {
        Self(UnsafeCell::new([0; 4]))
    }
    pub fn ptr(&self) -> Ptr {
        self.0.get() as Ptr
    }
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut Ptr) -> i32;
    fn GetProcAddress(module: Ptr, name: *const c_char) -> Ptr;
    fn GetCurrentProcess() -> Ptr;
    fn ReadProcessMemory(
        process: Ptr,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
}
unsafe fn read<T: Copy>(address: usize) -> Result<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut size = 0;
    if address == 0
        || ReadProcessMemory(
            GetCurrentProcess(),
            address as *const c_void,
            value.as_mut_ptr() as Ptr,
            std::mem::size_of::<T>(),
            &mut size,
        ) == 0
        || size != std::mem::size_of::<T>()
    {
        bail!("unreadable Qt value");
    }
    Ok(value.assume_init())
}
pub struct Api {
    pub network: usize,
    pub version: String,
    byte_drop: usize,
    byte_data: usize,
    url_drop: usize,
    url_encode: usize,
    variant_drop: usize,
    variant_int: usize,
    list_size: usize,
    list_at: usize,
    list_dispose: usize,
    request_url: usize,
    reply_url: usize,
    request_names: usize,
    request_header: usize,
    reply_pairs: usize,
    reply_status: usize,
    reply_error: usize,
    peek: usize,
    inherits: usize,
    buffer_data: usize,
    device_pos: usize,
}
impl Api {
    pub fn symbol(module: usize, name: &str) -> Result<usize> {
        let name = CString::new(name)?;
        let address = unsafe { GetProcAddress(module as Ptr, name.as_ptr()) };
        if address.is_null() {
            bail!("Qt export is unavailable: {}", name.to_string_lossy());
        }
        Ok(address as usize)
    }
    pub fn load() -> Result<Self> {
        let module = |name: &str| -> Result<usize> {
            let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let mut result = std::ptr::null_mut();
            if unsafe { GetModuleHandleExW(1, name.as_ptr(), &mut result) } == 0 {
                bail!(ModulesNotLoaded);
            }
            Ok(result as usize)
        };
        let core = module("Qt5Core.dll")?;
        let network = module("Qt5Network.dll")?;
        let version = unsafe {
            let f: unsafe extern "C" fn() -> *const c_char =
                std::mem::transmute(Self::symbol(core, "qVersion")?);
            CStr::from_ptr(f()).to_string_lossy().into_owned()
        };
        if !version.starts_with("5.15.") {
            bail!("HGSDK capture requires the verified Qt 5.15 x64 ABI (found {version})");
        }
        let c = |name| Self::symbol(core, name);
        let n = |name| Self::symbol(network, name);
        Ok(Self{network,version,
            byte_drop:c("??1QByteArray@@QEAA@XZ")?,byte_data:c("?constData@QByteArray@@QEBAPEBDXZ")?,
            url_drop:c("??1QUrl@@QEAA@XZ")?,url_encode:c("?toEncoded@QUrl@@QEBA?AVQByteArray@@V?$QUrlTwoFlags@W4UrlFormattingOption@QUrl@@W4ComponentFormattingOption@2@@@@Z")?,
            variant_drop:c("??1QVariant@@QEAA@XZ")?,variant_int:c("?toInt@QVariant@@QEBAHPEA_N@Z")?,
            list_size:c("?size@QListData@@QEBAHXZ")?,list_at:c("?at@QListData@@QEBAPEAPEAXH@Z")?,list_dispose:c("?dispose@QListData@@SAXPEAUData@1@@Z")?,
            request_url:n("?url@QNetworkRequest@@QEBA?AVQUrl@@XZ")?,reply_url:n("?url@QNetworkReply@@QEBA?AVQUrl@@XZ")?,
            request_names:n("?rawHeaderList@QNetworkRequest@@QEBA?AV?$QList@VQByteArray@@@@XZ")?,request_header:n("?rawHeader@QNetworkRequest@@QEBA?AVQByteArray@@AEBV2@@Z")?,
            reply_pairs:n("?rawHeaderPairs@QNetworkReply@@QEBAAEBV?$QList@U?$QPair@VQByteArray@@V1@@@@@XZ")?,
            reply_status:n("?attribute@QNetworkReply@@QEBA?AVQVariant@@W4Attribute@QNetworkRequest@@@Z")?,reply_error:n("?error@QNetworkReply@@QEBA?AW4NetworkError@1@XZ")?,
            peek:c("?peek@QIODevice@@QEAA_JPEAD_J@Z")?,inherits:c("?inherits@QObject@@QEBA_NPEBD@Z")?,buffer_data:c("?data@QBuffer@@QEBAAEBVQByteArray@@XZ")?,device_pos:c("?pos@QIODevice@@UEBA_JXZ")?})
    }
    unsafe fn destroy(&self, address: usize, value: Ptr) {
        let f: unsafe extern "C" fn(Ptr) = std::mem::transmute(address);
        f(value);
    }
    pub unsafe fn bytes(&self, value: Ptr, limit: usize) -> Result<(usize, Option<Vec<u8>>)> {
        self.bytes_from(value, 0, limit)
    }
    unsafe fn bytes_from(
        &self,
        value: Ptr,
        offset: usize,
        limit: usize,
    ) -> Result<(usize, Option<Vec<u8>>)> {
        let d = read::<usize>(value as usize)?;
        let size = read::<i32>(d.checked_add(4).context("Qt size overflow")?)?;
        if size < 0 {
            bail!("negative Qt byte array size");
        }
        let size = (size as usize)
            .checked_sub(offset)
            .context("Qt upload position exceeds its buffer")?;
        if size > limit {
            return Ok((size, None));
        }
        if size == 0 {
            return Ok((0, Some(Vec::new())));
        }
        let data: unsafe extern "C" fn(Ptr) -> Ptr = std::mem::transmute(self.byte_data);
        let address = (data(value) as usize)
            .checked_add(offset)
            .context("Qt buffer offset overflow")? as Ptr;
        let mut out = vec![0; size];
        let mut copied = 0;
        if ReadProcessMemory(
            GetCurrentProcess(),
            address,
            out.as_mut_ptr() as Ptr,
            size,
            &mut copied,
        ) == 0
            || copied != size
        {
            bail!("unreadable Qt byte array payload");
        }
        Ok((size, Some(out)))
    }
    unsafe fn returned_bytes(&self, call: impl FnOnce(Ptr), limit: usize) -> Result<Vec<u8>> {
        let value = Value::new();
        call(value.ptr());
        let result = self
            .bytes(value.ptr(), limit)
            .and_then(|(_, data)| data.context("Qt string exceeds limit"));
        self.destroy(self.byte_drop, value.ptr());
        result
    }
    pub unsafe fn url(&self, object: Ptr, reply: bool) -> Result<String> {
        let value = Value::new();
        let getter: unsafe extern "C" fn(Ptr, Ptr) -> Ptr = std::mem::transmute(if reply {
            self.reply_url
        } else {
            self.request_url
        });
        getter(object, value.ptr());
        let result = self
            .returned_bytes(
                |out| {
                    let encode: unsafe extern "C" fn(Ptr, Ptr, i32) -> Ptr =
                        std::mem::transmute(self.url_encode);
                    encode(value.ptr(), out, 0);
                },
                8192,
            )
            .and_then(|bytes| String::from_utf8(bytes).context("invalid Qt URL encoding"));
        self.destroy(self.url_drop, value.ptr());
        result
    }
    unsafe fn list_len(&self, list: Ptr) -> Result<usize> {
        let f: unsafe extern "C" fn(Ptr) -> i32 = std::mem::transmute(self.list_size);
        let n = f(list);
        if n < 0 || n > 1_000_000 {
            bail!("invalid Qt header list size");
        }
        Ok(n as usize)
    }
    unsafe fn list_node(&self, list: Ptr, index: usize) -> Ptr {
        let f: unsafe extern "C" fn(Ptr, i32) -> Ptr = std::mem::transmute(self.list_at);
        f(list, index as i32)
    }
    unsafe fn release_names(&self, list: Ptr) {
        // Qt 5.15 QList<QByteArray>: one inline, relocatable QByteArray per node.
        let Ok(d) = read::<usize>(list as usize) else {
            return;
        };
        if d == 0 {
            return;
        }
        let count = &*(d as *const AtomicI32);
        if count.load(Ordering::Acquire) == -1 {
            return;
        }
        if count.fetch_sub(1, Ordering::AcqRel) != 1 {
            return;
        }
        if let Ok(n) = self.list_len(list) {
            for index in 0..n {
                self.destroy(self.byte_drop, self.list_node(list, index));
            }
        }
        let dispose: unsafe extern "C" fn(Ptr) = std::mem::transmute(self.list_dispose);
        dispose(d as Ptr);
    }
    pub unsafe fn headers(&self, object: Ptr, reply: bool) -> Result<BTreeMap<String, String>> {
        let list = Value::new();
        let source = if reply {
            let f: unsafe extern "C" fn(Ptr) -> Ptr = std::mem::transmute(self.reply_pairs);
            f(object)
        } else {
            let f: unsafe extern "C" fn(Ptr, Ptr) -> Ptr = std::mem::transmute(self.request_names);
            f(object, list.ptr());
            list.ptr()
        };
        let result = (|| {
            let n = self.list_len(source)?;
            let mut headers = BTreeMap::new();
            let mut total = 0;
            for index in 0..n.min(64) {
                let node = self.list_node(source, index);
                let name_ptr = if reply {
                    read::<usize>(node as usize)? as Ptr
                } else {
                    node
                };
                let (_, name) = self.bytes(name_ptr, 256)?;
                let Some(name) = name else { continue };
                let name = String::from_utf8_lossy(&name).into_owned();
                let value = if reply {
                    let (_, value) = self.bytes((name_ptr as usize + 8) as Ptr, 4096)?;
                    value.unwrap_or_default()
                } else {
                    self.returned_bytes(
                        |out| {
                            let f: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> Ptr =
                                std::mem::transmute(self.request_header);
                            f(object, out, name_ptr);
                        },
                        4096,
                    )
                    .unwrap_or_default()
                };
                let value = String::from_utf8_lossy(&value).into_owned();
                if total + name.len() + value.len() <= 8192 {
                    total += name.len() + value.len();
                    headers.insert(name, value);
                }
            }
            Ok(headers)
        })();
        if !reply {
            self.release_names(source);
        }
        result
    }
    pub unsafe fn request_body(
        &self,
        device: Ptr,
        limit: usize,
    ) -> Result<Option<(usize, Option<Vec<u8>>)>> {
        if device.is_null() {
            return Ok(Some((0, Some(Vec::new()))));
        }
        let check: unsafe extern "C" fn(Ptr, *const c_char) -> bool =
            std::mem::transmute(self.inherits);
        if !check(device, b"QBuffer\0".as_ptr() as *const c_char) {
            return Ok(None);
        }
        let data: unsafe extern "C" fn(Ptr) -> Ptr = std::mem::transmute(self.buffer_data);
        let position: unsafe extern "C" fn(Ptr) -> i64 = std::mem::transmute(self.device_pos);
        let position = usize::try_from(position(device)).context("invalid Qt upload position")?;
        self.bytes_from(data(device), position, limit).map(Some)
    }
    pub unsafe fn response_body(
        &self,
        reply: Ptr,
        limit: usize,
    ) -> Result<(usize, Option<Vec<u8>>)> {
        // Peek never advances the reply. Probe a short buffer first so small
        // responses do not allocate one full-mode-sized buffer each.
        let mut bytes = vec![0; (limit + 1).min(64 * 1024 + 1)];
        let peek: unsafe extern "C" fn(Ptr, *mut u8, i64) -> i64 = std::mem::transmute(self.peek);
        let mut n = peek(reply, bytes.as_mut_ptr(), bytes.len() as i64);
        if n == bytes.len() as i64 && bytes.len() <= limit {
            bytes.resize(limit + 1, 0);
            n = peek(reply, bytes.as_mut_ptr(), bytes.len() as i64);
        }
        if n < 0 {
            bail!("Qt response peek failed");
        }
        let n = n as usize;
        if n > limit {
            return Ok((n, None));
        }
        bytes.truncate(n);
        bytes.shrink_to_fit();
        Ok((n, Some(bytes)))
    }
    pub unsafe fn status(&self, reply: Ptr) -> (Option<i32>, i32) {
        let value = Value::new();
        let attribute: unsafe extern "C" fn(Ptr, Ptr, i32) -> Ptr =
            std::mem::transmute(self.reply_status);
        attribute(reply, value.ptr(), 0);
        let mut ok = false;
        let number: unsafe extern "C" fn(Ptr, *mut bool) -> i32 =
            std::mem::transmute(self.variant_int);
        let status = number(value.ptr(), &mut ok);
        self.destroy(self.variant_drop, value.ptr());
        let error: unsafe extern "C" fn(Ptr) -> i32 = std::mem::transmute(self.reply_error);
        (
            if ok && (100..=599).contains(&status) {
                Some(status)
            } else {
                None
            },
            error(reply),
        )
    }
}
