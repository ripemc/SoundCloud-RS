//! Native Windows PlayReady / Media Foundation bindings for protected SoundCloud playback.
//!
//! This module replaces the old C++ shim: all COM/WinRT objects, the CDM session,
//! the protected MediaEngine and the callback objects are implemented in Rust
//! using the `windows` crate. The engine must be created and used on a single
//! MTA thread.
#![allow(non_snake_case)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use windows::Foundation::Collections::{IPropertySet, PropertySet};
use windows::Foundation::PropertyValue;
use windows::Media::Protection::IMediaProtectionPMPServer;
use windows::Win32::Foundation::{
    E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_POINTER, E_UNEXPECTED, HGLOBAL, PROPERTYKEY, S_OK,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::{
    CAPROPVARIANT, CreateStreamOnHGlobal, PROPVARIANT, PROPVARIANT_0_0, PropVariantClear,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc,
    CoTaskMemFree, IStream, STATFLAG, STATFLAG_NONAME, STATFLAG_NOOPEN, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4, VT_UNKNOWN, VT_VARIANT, VT_VECTOR};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PSCreateMemoryPropertyStore};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};
use windows::core::{
    BOOL, BSTR, Error, GUID, HRESULT, HSTRING, IInspectable, IUnknown, Interface, PCWSTR, PWSTR,
    Ref, Result as WinResult, implement,
};

// MF_EME_* and MF_CONTENTDECRYPTIONMODULE_STOREPATH are missing from windows-rs
// generated bindings; the values below come from mfmediaengine.h and
// mfcontentdecryptionmodule.h.
const EME_ORIGIN_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1218a3e2_cfb0_4c98_90e5_5f5818d4b67e),
    pid: 2,
};
const CONTENT_DECRYPTION_MODULE_STORE_PATH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x77d993b9_ba61_4bb7_92c6_18c86a189c06),
    pid: 2,
};
const EME_AUDIO_CAPABILITIES: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x980fbb84_297d_4ea7_895f_bcf28a462881),
    pid: 6,
};
const EME_VIDEO_CAPABILITIES: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb172f83d_30dd_4c10_8006_ed53da4d3bdb),
    pid: 7,
};
const EME_PERSISTED_STATE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x5d4df6ae_9af1_4e3d_955b_0e4bd22fedf0),
    pid: 5,
};
const EME_DISTINCTIVE_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x7dc9c4a5_12be_497e_8bff_9b60b2dc5845),
    pid: 4,
};
const GUID_CLASS_NAME: GUID = GUID::from_u128(0x77631a31_e5e7_4785_bf17_20f57b224802);
const GUID_OBJECT_STREAM: GUID = GUID::from_u128(0x3e73735c_e6c0_481d_8260_ee5db1343b5f);
const CLSID_EME_STORE_ACTIVATE: GUID = GUID::from_u128(0x2df7b51e_797b_4d06_be71_d14a52cf8421);

const PLAYREADY_SYSTEM_ID: &str = "com.microsoft.playready.recommendation";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn werr(context: &str, error: Error) -> anyhow::Error {
    anyhow!("{context}: {error}")
}

fn pump_pending_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn pump_messages(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        pump_pending_messages();
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------------------
// Property store / PROPVARIANT helpers

unsafe fn pv0(pv: &mut PROPVARIANT) -> &mut PROPVARIANT_0_0 {
    unsafe { &mut *(pv as *mut PROPVARIANT as *mut PROPVARIANT_0_0) }
}

fn make_memory_store() -> Result<IPropertyStore> {
    let mut raw: *mut c_void = ptr::null_mut();
    unsafe { PSCreateMemoryPropertyStore(&IPropertyStore::IID, &mut raw) }
        .map_err(|e| werr("PlayReady property store failed", e))?;
    if raw.is_null() {
        bail!("PlayReady property store failed");
    }
    Ok(unsafe { IPropertyStore::from_raw(raw) })
}

fn set_store_string(store: &IPropertyStore, key: &PROPERTYKEY, value: &str) -> Result<()> {
    let wide_value = wide(value);
    let bytes = wide_value.len() * size_of::<u16>();
    let mem = unsafe { CoTaskMemAlloc(bytes) } as *mut u16;
    if mem.is_null() {
        bail!("PlayReady property allocation failed");
    }
    unsafe {
        ptr::copy_nonoverlapping(wide_value.as_ptr(), mem, wide_value.len());
    }
    let mut pv = PROPVARIANT::default();
    unsafe {
        let inner = pv0(&mut pv);
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(mem);
    }
    let result = unsafe { store.SetValue(key, &pv) };
    unsafe {
        let _ = PropVariantClear(&mut pv);
    }
    result.map_err(|e| werr("PlayReady property write failed", e))
}

fn set_store_uint32(store: &IPropertyStore, key: &PROPERTYKEY, value: u32) -> Result<()> {
    let mut pv = PROPVARIANT::default();
    unsafe {
        let inner = pv0(&mut pv);
        inner.vt = VT_UI4;
        inner.Anonymous.ulVal = value;
    }
    let result = unsafe { store.SetValue(key, &pv) };
    unsafe {
        let _ = PropVariantClear(&mut pv);
    }
    result.map_err(|e| werr("PlayReady property write failed", e))
}

fn set_store_empty_variant_vector(store: &IPropertyStore, key: &PROPERTYKEY) -> Result<()> {
    let mut pv = PROPVARIANT::default();
    unsafe {
        let inner = pv0(&mut pv);
        inner.vt = VT_VARIANT | VT_VECTOR;
        inner.Anonymous.capropvar = CAPROPVARIANT::default();
    }
    let result = unsafe { store.SetValue(key, &pv) };
    unsafe {
        let _ = PropVariantClear(&mut pv);
    }
    result.map_err(|e| werr("PlayReady property write failed", e))
}

fn set_store_video_capabilities(store: &IPropertyStore, key: &PROPERTYKEY) -> Result<()> {
    let video_store = make_memory_store()?;
    let video_unknown: IUnknown = video_store
        .cast()
        .map_err(|e| werr("PlayReady video capabilities failed", e))?;
    let elem = unsafe { CoTaskMemAlloc(size_of::<PROPVARIANT>()) } as *mut PROPVARIANT;
    if elem.is_null() {
        bail!("PlayReady video capabilities allocation failed");
    }
    unsafe {
        elem.write(PROPVARIANT::default());
        let child = pv0(&mut *elem);
        child.vt = VT_UNKNOWN;
        child.Anonymous.punkVal = ManuallyDrop::new(Some(video_unknown));
    }
    let mut pv = PROPVARIANT::default();
    unsafe {
        let inner = pv0(&mut pv);
        inner.vt = VT_VARIANT | VT_VECTOR;
        inner.Anonymous.capropvar = CAPROPVARIANT {
            cElems: 1,
            pElems: elem,
        };
    }
    let result = unsafe { store.SetValue(key, &pv) };
    unsafe {
        let _ = PropVariantClear(&mut pv);
    }
    result.map_err(|e| werr("PlayReady property write failed", e))
}

fn make_cdm_configs() -> Result<IPropertyStore> {
    let store = make_memory_store()?;
    set_store_empty_variant_vector(&store, &EME_AUDIO_CAPABILITIES)?;
    set_store_video_capabilities(&store, &EME_VIDEO_CAPABILITIES)?;
    // MF_MEDIAKEYS_REQUIREMENT_REQUIRED = 1.
    set_store_uint32(&store, &EME_PERSISTED_STATE, 1)?;
    set_store_uint32(&store, &EME_DISTINCTIVE_ID, 1)?;
    Ok(store)
}

// ---------------------------------------------------------------------------
// CDM session callback object

#[derive(Default)]
struct SessionState {
    challenge: Mutex<Vec<u8>>,
    got_challenge: AtomicBool,
    key_status_changed: AtomicBool,
}

#[implement(IMFContentDecryptionModuleSessionCallbacks)]
struct SessionCallbacks {
    state: Arc<SessionState>,
}

impl IMFContentDecryptionModuleSessionCallbacks_Impl for SessionCallbacks_Impl {
    fn KeyMessage(
        &self,
        messagetype: MF_MEDIAKEYSESSION_MESSAGETYPE,
        message: *const u8,
        messagesize: u32,
        _destinationurl: &PCWSTR,
    ) -> WinResult<()> {
        if messagetype == MF_MEDIAKEYSESSION_MESSAGETYPE_LICENSE_REQUEST
            && !message.is_null()
            && messagesize > 0
            && !self.state.got_challenge.load(Ordering::SeqCst)
        {
            let bytes =
                unsafe { std::slice::from_raw_parts(message, messagesize as usize) }.to_vec();
            if let Ok(mut guard) = self.state.challenge.lock() {
                if guard.is_empty() {
                    *guard = bytes;
                    self.state.got_challenge.store(true, Ordering::SeqCst);
                }
            }
        }
        Ok(())
    }

    fn KeyStatusChanged(&self) -> WinResult<()> {
        self.state.key_status_changed.store(true, Ordering::SeqCst);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// PMP host wrapper. The PlayReady CDM hands us either IMFPMPHost or
// IMFPMPHostApp; ActivateClassById needs to run CLSID_EMEStoreActivate inside
// the PMP host.

enum PmpHostInner {
    Host(IMFPMPHost),
    App(IMFPMPHostApp),
}

#[implement(IMFPMPHostApp)]
struct PmpHostApp {
    inner: PmpHostInner,
}

impl IMFPMPHostApp_Impl for PmpHostApp_Impl {
    fn LockProcess(&self) -> WinResult<()> {
        match &self.inner {
            PmpHostInner::Host(host) => unsafe { host.LockProcess() },
            PmpHostInner::App(app) => unsafe { app.LockProcess() },
        }
    }

    fn UnlockProcess(&self) -> WinResult<()> {
        match &self.inner {
            PmpHostInner::Host(host) => unsafe { host.UnlockProcess() },
            PmpHostInner::App(app) => unsafe { app.UnlockProcess() },
        }
    }

    fn ActivateClassById(
        &self,
        id: &PCWSTR,
        pstream: Ref<IStream>,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> WinResult<()> {
        match &self.inner {
            PmpHostInner::App(app) => {
                let stream_raw = pstream
                    .as_ref()
                    .map(Interface::as_raw)
                    .unwrap_or(ptr::null_mut());
                let hr = unsafe {
                    (Interface::vtable(app).ActivateClassById)(
                        app.as_raw(),
                        *id,
                        stream_raw,
                        riid,
                        ppv,
                    )
                };
                hr.ok()
            }
            PmpHostInner::Host(host) => unsafe {
                let mut attrs = None;
                MFCreateAttributes(&mut attrs, 3)?;
                let attrs = attrs.ok_or_else(|| Error::from(E_FAIL))?;
                attrs.SetString(&GUID_CLASS_NAME, *id)?;
                if let Some(stream) = pstream.as_ref() {
                    let mut stat = STATSTG::default();
                    stream.Stat(&mut stat, STATFLAG(STATFLAG_NOOPEN.0 | STATFLAG_NONAME.0))?;
                    let mut blob = vec![0u8; stat.cbSize as usize];
                    let mut read = 0u32;
                    if !blob.is_empty() {
                        let hr = stream.Read(
                            blob.as_mut_ptr() as *mut c_void,
                            blob.len() as u32,
                            Some(&mut read),
                        );
                        hr.ok()?;
                    }
                    attrs.SetBlob(&GUID_OBJECT_STREAM, &blob[..read as usize])?;
                }
                let out_stream = CreateStreamOnHGlobal(HGLOBAL(ptr::null_mut()), true)?;
                MFSerializeAttributesToStream(&attrs, 0, &out_stream)?;
                out_stream.Seek(0, STREAM_SEEK_SET, None)?;
                let activator: IMFActivate =
                    host.CreateObjectByCLSID(&CLSID_EME_STORE_ACTIVATE, &out_stream)?;
                let hr =
                    (Interface::vtable(&activator).ActivateObject)(activator.as_raw(), riid, ppv);
                hr.ok()
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Media source wrapper: forwards IMFMediaSource and provides PlayReady ITAs.

#[implement(IMFMediaSource, IMFTrustedInput, IMFPMPClient)]
struct SourceWrapper {
    inner: IMFMediaSource,
    trusted: IMFTrustedInput,
    itas: Mutex<HashMap<u32, IUnknown>>,
}

impl SourceWrapper {
    fn warm(&self) {
        let riid = IMFInputTrustAuthority::IID;
        match unsafe { self.trusted.GetInputTrustAuthority(0, &riid) } {
            Ok(ita) => {
                if let Ok(mut map) = self.itas.lock() {
                    map.insert(0, ita);
                }
            }
            Err(_) => {}
        }
    }
}

impl windows::Win32::Media::MediaFoundation::IMFMediaEventGenerator_Impl for SourceWrapper_Impl {
    fn GetEvent(
        &self,
        dwflags: windows::Win32::Media::MediaFoundation::MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
    ) -> WinResult<IMFMediaEvent> {
        unsafe { self.inner.GetEvent(dwflags) }
    }

    fn BeginGetEvent(
        &self,
        pcallback: Ref<windows::Win32::Media::MediaFoundation::IMFAsyncCallback>,
        punkstate: Ref<IUnknown>,
    ) -> WinResult<()> {
        unsafe {
            self.inner
                .BeginGetEvent(pcallback.as_ref(), punkstate.as_ref())
        }
    }

    fn EndGetEvent(&self, presult: Ref<IMFAsyncResult>) -> WinResult<IMFMediaEvent> {
        unsafe { self.inner.EndGetEvent(presult.as_ref()) }
    }

    fn QueueEvent(
        &self,
        met: u32,
        guidextendedtype: *const GUID,
        hrstatus: HRESULT,
        pvvalue: *const PROPVARIANT,
    ) -> WinResult<()> {
        unsafe {
            self.inner
                .QueueEvent(met, guidextendedtype, hrstatus, pvvalue)
        }
    }
}

impl windows::Win32::Media::MediaFoundation::IMFMediaSource_Impl for SourceWrapper_Impl {
    fn GetCharacteristics(&self) -> WinResult<u32> {
        unsafe { self.inner.GetCharacteristics() }
    }

    fn CreatePresentationDescriptor(&self) -> WinResult<IMFPresentationDescriptor> {
        unsafe { self.inner.CreatePresentationDescriptor() }
    }

    fn Start(
        &self,
        ppresentationdescriptor: Ref<IMFPresentationDescriptor>,
        pguidtimeformat: *const GUID,
        pvarstartposition: *const PROPVARIANT,
    ) -> WinResult<()> {
        let r = unsafe {
            self.inner.Start(
                ppresentationdescriptor.as_ref(),
                pguidtimeformat,
                pvarstartposition,
            )
        };
        r
    }

    fn Stop(&self) -> WinResult<()> {
        unsafe { self.inner.Stop() }
    }

    fn Pause(&self) -> WinResult<()> {
        unsafe { self.inner.Pause() }
    }

    fn Shutdown(&self) -> WinResult<()> {
        unsafe { self.inner.Shutdown() }
    }
}

impl IMFTrustedInput_Impl for SourceWrapper_Impl {
    fn GetInputTrustAuthority(&self, dwstreamid: u32, riid: *const GUID) -> WinResult<IUnknown> {
        let requested = unsafe { *riid };
        unsafe {
            let pd = self.inner.CreatePresentationDescriptor()?;
            let count = pd.GetStreamDescriptorCount()?;
            if count > 0 {
                let mut selected = BOOL::from(false);
                let mut sd: Option<IMFStreamDescriptor> = None;
                pd.GetStreamDescriptorByIndex(0, &mut selected, &mut sd)?;
                if let Some(sd) = sd {
                    if sd.GetUINT32(&MF_SD_PROTECTED).unwrap_or(0) == 0 {
                        return Err(Error::from(
                            windows::Win32::Media::MediaFoundation::MF_E_NOT_PROTECTED,
                        ));
                    }
                }
            }
        }
        if let Ok(map) = self.itas.lock() {
            if let Some(existing) = map.get(&dwstreamid) {
                return Ok(existing.clone());
            }
            if requested == IMFInputTrustAuthority::IID {
                if let Some(existing) = map.get(&0) {
                    return Ok(existing.clone());
                }
            }
        }
        let raw = unsafe { self.trusted.GetInputTrustAuthority(0, riid) }
            .or_else(|_| unsafe { self.trusted.GetInputTrustAuthority(dwstreamid, riid) })?;
        if let Ok(mut map) = self.itas.lock() {
            map.insert(dwstreamid, raw.clone());
        }
        Ok(raw)
    }
}

impl IMFPMPClient_Impl for SourceWrapper_Impl {
    fn SetPMPHost(&self, _ppmphost: Ref<IMFPMPHost>) -> WinResult<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// IMFMediaEngineExtension: route the fake source URL to our wrapped source.

#[implement(IMFMediaEngineExtension)]
struct EngineExtension {
    source: IMFMediaSource,
    pending: AtomicBool,
}

impl IMFMediaEngineExtension_Impl for EngineExtension_Impl {
    fn CanPlayType(
        &self,
        _audioonly: BOOL,
        _mimetype: &BSTR,
    ) -> WinResult<windows::Win32::Media::MediaFoundation::MF_MEDIA_ENGINE_CANPLAY> {
        Ok(MF_MEDIA_ENGINE_CANPLAY_NOT_SUPPORTED)
    }

    fn BeginCreateObject(
        &self,
        _bstrurl: &BSTR,
        _pbytestream: Ref<windows::Win32::Media::MediaFoundation::IMFByteStream>,
        r#type: windows::Win32::Media::MediaFoundation::MF_OBJECT_TYPE,
        _ppiunknowncancelcookie: windows::core::OutRef<IUnknown>,
        pcallback: Ref<windows::Win32::Media::MediaFoundation::IMFAsyncCallback>,
        punkstate: Ref<IUnknown>,
    ) -> WinResult<()> {
        if r#type != MF_OBJECT_MEDIASOURCE {
            return Err(Error::from(E_UNEXPECTED));
        }
        let callback = pcallback.as_ref().ok_or_else(|| Error::from(E_POINTER))?;
        let source_unknown: IUnknown =
            self.source.cast().map_err(|_| Error::from(E_NOINTERFACE))?;
        let result = unsafe {
            MFCreateAsyncResult(Some(&source_unknown), Some(callback), punkstate.as_ref())?
        };
        unsafe { result.SetStatus(S_OK)? };
        self.pending.store(true, Ordering::SeqCst);
        unsafe { callback.Invoke(&result)? };
        Ok(())
    }

    fn CancelObjectCreation(&self, _piunknowncancelcookie: Ref<IUnknown>) -> WinResult<()> {
        Err(Error::from(E_UNEXPECTED))
    }

    fn EndCreateObject(&self, presult: Ref<IMFAsyncResult>) -> WinResult<IUnknown> {
        if !self.pending.swap(false, Ordering::SeqCst) {
            return Err(Error::from(E_UNEXPECTED));
        }
        let result = presult.as_ref().ok_or_else(|| Error::from(E_POINTER))?;
        unsafe { result.GetStatus()? };
        unsafe { result.GetObject() }
    }
}

// ---------------------------------------------------------------------------
// Protection manager: exposes the CDM's PMP server to Media Foundation and
// implements the WinRT IMediaProtectionManager property set required by the
// protected MediaEngine.

#[repr(transparent)]
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct IMediaProtectionManager(windows::core::IInspectable);

unsafe impl Interface for IMediaProtectionManager {
    type Vtable = IMediaProtectionManagerVtbl;
    const IID: GUID = GUID::from_u128(0x45694947_c741_434b_a79e_474c12d93d2f);
}

impl windows::core::RuntimeName for IMediaProtectionManager {
    const NAME: &'static str = "Windows.Media.Protection.IMediaProtectionManager";
}

impl windows::core::RuntimeType for IMediaProtectionManager {
    const SIGNATURE: windows::core::imp::ConstBuffer =
        windows::core::imp::ConstBuffer::for_interface::<Self>();
}

#[repr(C)]
pub(crate) struct IMediaProtectionManagerVtbl {
    pub base__: windows::core::IInspectable_Vtbl,
    pub ServiceRequested: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT,
    pub RemoveServiceRequested: unsafe extern "system" fn(*mut c_void, i64) -> HRESULT,
    pub RebootNeeded: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT,
    pub RemoveRebootNeeded: unsafe extern "system" fn(*mut c_void, i64) -> HRESULT,
    pub ComponentLoadFailed:
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT,
    pub RemoveComponentLoadFailed: unsafe extern "system" fn(*mut c_void, i64) -> HRESULT,
    pub Properties: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

impl IMediaProtectionManagerVtbl {
    pub const fn new<
        Identity: windows::core::IUnknownImpl<Impl = ProtectionManager>,
        const OFFSET: isize,
    >() -> Self {
        unsafe extern "system" fn unimplemented_event(
            _this: *mut c_void,
            _handler: *mut c_void,
            _token: *mut i64,
        ) -> HRESULT {
            E_NOTIMPL
        }
        unsafe extern "system" fn unimplemented_remove(_this: *mut c_void, _token: i64) -> HRESULT {
            E_NOTIMPL
        }
        unsafe extern "system" fn Properties<
            Identity: windows::core::IUnknownImpl<Impl = ProtectionManager>,
            const OFFSET: isize,
        >(
            this: *mut c_void,
            value: *mut *mut c_void,
        ) -> HRESULT {
            unsafe {
                if value.is_null() {
                    return E_POINTER;
                }
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                let imp = windows::core::IUnknownImpl::get_impl(this);
                match imp.props.cast::<IPropertySet>() {
                    Ok(props) => {
                        *value = props.into_raw();
                        S_OK
                    }
                    Err(err) => err.into(),
                }
            }
        }
        Self {
            base__: windows::core::IInspectable_Vtbl::new::<
                Identity,
                IMediaProtectionManager,
                OFFSET,
            >(),
            ServiceRequested: unimplemented_event,
            RemoveServiceRequested: unimplemented_remove,
            RebootNeeded: unimplemented_event,
            RemoveRebootNeeded: unimplemented_remove,
            ComponentLoadFailed: unimplemented_event,
            RemoveComponentLoadFailed: unimplemented_remove,
            Properties: Properties::<Identity, OFFSET>,
        }
    }

    pub fn matches(iid: &GUID) -> bool {
        iid == &<IMediaProtectionManager as Interface>::IID
    }
}

#[implement(IMediaProtectionManager, IMFContentProtectionManager)]
pub(crate) struct ProtectionManager {
    cdm: IMFContentDecryptionModule,
    props: PropertySet,
}

impl IMFContentProtectionManager_Impl for ProtectionManager_Impl {
    fn BeginEnableContent(
        &self,
        penableractivate: Ref<IMFActivate>,
        _ptopo: Ref<windows::Win32::Media::MediaFoundation::IMFTopology>,
        pcallback: Ref<windows::Win32::Media::MediaFoundation::IMFAsyncCallback>,
        punkstate: Ref<IUnknown>,
    ) -> WinResult<()> {
        let result = unsafe {
            MFCreateAsyncResult(None::<&IUnknown>, pcallback.as_ref(), punkstate.as_ref())?
        };
        let mut status = S_OK;
        let mut delegated = false;
        if let Some(activation) = penableractivate.as_ref() {
            match unsafe { activation.ActivateObject::<IUnknown>() } {
                Ok(unknown) => match unknown.cast::<IMFContentEnabler>() {
                    Ok(enabler) => match unsafe { self.cdm.SetContentEnabler(&enabler, &result) } {
                        Ok(()) => delegated = true,
                        Err(err) => status = err.code(),
                    },
                    Err(err) => status = err.code(),
                },
                Err(err) => status = err.code(),
            }
        } else {
            status = E_POINTER;
        }
        if !delegated {
            let _ = unsafe { result.SetStatus(status) };
            let _ = unsafe { MFInvokeCallback(&result) };
        }
        Ok(())
    }

    fn EndEnableContent(&self, _presult: Ref<IMFAsyncResult>) -> WinResult<()> {
        Ok(())
    }
}

fn make_protection_props(pmp_server: &IMediaProtectionPMPServer) -> Result<PropertySet> {
    let props = PropertySet::new().map_err(|e| werr("Protected property set failed", e))?;
    let pmp: IInspectable = pmp_server
        .cast()
        .map_err(|e| werr("Protected PMP server failed", e))?;
    props
        .Insert(
            &HSTRING::from("Windows.Media.Protection.MediaProtectionPMPServer"),
            Some(&pmp),
        )
        .map_err(|e| werr("Protected PMP property failed", e))?;

    let system_id = HSTRING::from("{F4637010-03C3-42CD-B932-B48ADF3A6A54}");
    let systems = PropertySet::new().map_err(|e| werr("Protected systems map failed", e))?;
    let trusted_input = PropertyValue::CreateString(&HSTRING::from(
        "Windows.Media.Protection.PlayReady.PlayReadyWinRTTrustedInput",
    ))
    .map_err(|e| werr("Protected trusted input property failed", e))?;
    systems
        .Insert(&system_id, Some(&trusted_input))
        .map_err(|e| werr("Protected trusted input map failed", e))?;
    let systems_inspectable: IInspectable = systems
        .cast()
        .map_err(|e| werr("Protected systems map cast failed", e))?;
    props
        .Insert(
            &HSTRING::from("Windows.Media.Protection.MediaProtectionSystemIdMapping"),
            Some(&systems_inspectable),
        )
        .map_err(|e| werr("Protected system mapping failed", e))?;

    let system_id_value =
        PropertyValue::CreateString(&HSTRING::from("{F4637010-03C3-42CD-B932-B48ADF3A6A54}"))
            .map_err(|e| werr("Protected system id failed", e))?;
    props
        .Insert(
            &HSTRING::from("Windows.Media.Protection.MediaProtectionSystemId"),
            Some(&system_id_value),
        )
        .map_err(|e| werr("Protected system id property failed", e))?;

    let container =
        PropertyValue::CreateString(&HSTRING::from("{9A04F079-9840-4286-AB92-E65BE0885F95}"))
            .map_err(|e| werr("Protected container id failed", e))?;
    props
        .Insert(
            &HSTRING::from("Windows.Media.Protection.MediaProtectionContainerGuid"),
            Some(&container),
        )
        .map_err(|e| werr("Protected container property failed", e))?;
    Ok(props)
}

// ---------------------------------------------------------------------------
// MediaEngine notify callback

#[derive(Default)]
struct NotifyState {
    failed: AtomicBool,
    ended: AtomicBool,
    playing: AtomicBool,
    error_stage: Mutex<i64>,
    error_code: Mutex<i64>,
}

#[implement(IMFMediaEngineNotify)]
struct EngineNotify {
    state: Arc<NotifyState>,
}

impl IMFMediaEngineNotify_Impl for EngineNotify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> WinResult<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            if let Ok(mut guard) = self.state.error_stage.lock() {
                *guard = param1 as i64;
            }
            if let Ok(mut guard) = self.state.error_code.lock() {
                *guard = param2 as i64;
            }
            self.state.failed.store(true, Ordering::SeqCst);
        } else if event == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 {
            self.state.ended.store(true, Ordering::SeqCst);
        } else if event == MF_MEDIA_ENGINE_EVENT_PLAYING.0 as u32 {
            self.state.playing.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// PlayReady engine

pub struct PlayReadyEngine {
    cdm: IMFContentDecryptionModule,
    session: IMFContentDecryptionModuleSession,
    _callbacks: IMFContentDecryptionModuleSessionCallbacks,
    _pmp_host: IMFPMPHostApp,
    pmp_server: IMediaProtectionPMPServer,
    trusted_input: Option<IMFTrustedInput>,
    _source: Option<IMFMediaSource>,
    _extension: Option<IMFMediaEngineExtension>,
    _protection: Option<IMFContentProtectionManager>,
    notify: Option<IMFMediaEngineNotify>,
    notify_state: Arc<NotifyState>,
    engine: Option<IMFMediaEngine>,
    _protected_engine: Option<IMFMediaEngineProtectedContent>,
    volume: f64,
    key_usable: bool,
}

pub struct WarmEngine {
    _cdm: IMFContentDecryptionModule,
    _pmp_host: IMFPMPHostApp,
    _pmp_server: IMediaProtectionPMPServer,
    _trusted: IMFTrustedInput,
    _ita: IUnknown,
    _session: Option<IMFContentDecryptionModuleSession>,
    _callbacks: Option<IMFContentDecryptionModuleSessionCallbacks>,
}

impl PlayReadyEngine {
    fn new_native_cdm(
        store_path: &str,
        origin_id: &str,
    ) -> Result<(
        IMFContentDecryptionModule,
        IMFPMPHostApp,
        IMediaProtectionPMPServer,
    )> {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        unsafe { MFStartup(MF_VERSION, 0) }
            .map_err(|e| werr("Media Foundation startup failed", e))?;

        let class_factory: IMFMediaEngineClassFactory4 = unsafe {
            CoCreateInstance(
                &windows::Win32::Media::MediaFoundation::CLSID_MFMediaEngineClassFactory,
                None::<&IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(|e| werr("PlayReady factory unavailable", e))?;

        let key = wide(PLAYREADY_SYSTEM_ID);
        let mut factory_raw: *mut c_void = ptr::null_mut();
        unsafe {
            class_factory.CreateContentDecryptionModuleFactory(
                PCWSTR(key.as_ptr()),
                &IMFContentDecryptionModuleFactory::IID,
                &mut factory_raw,
            )
        }
        .map_err(|e| werr("PlayReady CDM unavailable", e))?;
        if factory_raw.is_null() {
            bail!("PlayReady CDM unavailable");
        }
        let factory: IMFContentDecryptionModuleFactory =
            unsafe { Interface::from_raw(factory_raw) };

        let configs = make_cdm_configs()?;
        let access: IMFContentDecryptionModuleAccess = unsafe {
            factory.CreateContentDecryptionModuleAccess(PCWSTR(key.as_ptr()), &[Some(configs)])
        }
        .map_err(|e| werr("PlayReady access creation failed", e))?;

        let cdm_props = make_memory_store()?;
        set_store_string(&cdm_props, &EME_ORIGIN_ID, origin_id)?;
        set_store_string(
            &cdm_props,
            &CONTENT_DECRYPTION_MODULE_STORE_PATH,
            store_path,
        )?;
        let cdm = unsafe { access.CreateContentDecryptionModule(&cdm_props) }
            .map_err(|e| werr("PlayReady CDM creation failed", e))?;

        let services: IMFGetService = cdm
            .cast()
            .map_err(|e| werr("PlayReady service lookup failed", e))?;
        let pmp_host: IMFPMPHostApp = if let Ok(host) =
            unsafe { services.GetService::<IMFPMPHost>(&MF_CONTENTDECRYPTIONMODULE_SERVICE) }
        {
            let wrapper = PmpHostApp {
                inner: PmpHostInner::Host(host),
            };
            wrapper.into()
        } else {
            let app = unsafe {
                services.GetService::<IMFPMPHostApp>(&MF_CONTENTDECRYPTIONMODULE_SERVICE)
            }
            .map_err(|e| werr("PlayReady PMP host unavailable", e))?;
            let wrapper = PmpHostApp {
                inner: PmpHostInner::App(app),
            };
            wrapper.into()
        };
        unsafe { cdm.SetPMPHostApp(&pmp_host) }
            .map_err(|e| werr("PlayReady PMP host failed", e))?;
        let pmp_server: IMediaProtectionPMPServer = unsafe {
            services.GetService::<IMediaProtectionPMPServer>(&MF_CONTENTDECRYPTIONMODULE_SERVICE)
        }
        .map_err(|e| werr("PlayReady PMP server unavailable", e))?;
        Ok((cdm, pmp_host, pmp_server))
    }

    pub fn warm(store_path: &str, origin_id: &str, pssh: Option<&[u8]>) -> Result<WarmEngine> {
        let (cdm, pmp_host, pmp_server) = Self::new_native_cdm(store_path, origin_id)?;
        let trusted = unsafe { cdm.CreateTrustedInput(&[]) }
            .map_err(|e| werr("PlayReady trusted input failed", e))?;
        let riid = IMFInputTrustAuthority::IID;
        let ita = unsafe { trusted.GetInputTrustAuthority(0, &riid) }
            .map_err(|e| werr("PlayReady trusted input warm failed", e))?;
        let mut warm_session = None;
        let mut warm_callbacks = None;
        if let Some(pssh) = pssh.filter(|p| p.len() >= 24) {
            let state = Arc::new(SessionState::default());
            let callbacks: IMFContentDecryptionModuleSessionCallbacks = SessionCallbacks {
                state: state.clone(),
            }
            .into();
            if let Ok(session) =
                unsafe { cdm.CreateSession(MF_MEDIAKEYSESSION_TYPE_TEMPORARY, &callbacks) }
            {
                let cenc = wide("cenc");
                if unsafe { session.GenerateRequest(PCWSTR(cenc.as_ptr()), pssh) }.is_ok() {
                    for _ in 0..400 {
                        if state.got_challenge.load(Ordering::SeqCst) {
                            break;
                        }
                        pump_messages(10);
                    }
                    warm_session = Some(session);
                    warm_callbacks = Some(callbacks);
                }
            }
        }
        Ok(WarmEngine {
            _cdm: cdm,
            _pmp_host: pmp_host,
            _pmp_server: pmp_server,
            _trusted: trusted,
            _ita: ita,
            _session: warm_session,
            _callbacks: warm_callbacks,
        })
    }

    pub fn create(pssh: &[u8], store_path: &str, origin_id: &str) -> Result<(Self, Vec<u8>)> {
        if pssh.len() < 24 {
            bail!("PlayReady PSSH is missing");
        }
        let (cdm, pmp_host, pmp_server) = Self::new_native_cdm(store_path, origin_id)?;

        let state = Arc::new(SessionState::default());
        let callbacks: IMFContentDecryptionModuleSessionCallbacks = SessionCallbacks {
            state: state.clone(),
        }
        .into();
        let session = unsafe { cdm.CreateSession(MF_MEDIAKEYSESSION_TYPE_TEMPORARY, &callbacks) }
            .map_err(|e| werr("PlayReady session creation failed", e))?;
        let cenc = wide("cenc");
        unsafe { session.GenerateRequest(PCWSTR(cenc.as_ptr()), pssh) }
            .map_err(|e| werr("PlayReady license request failed", e))?;

        for _ in 0..500 {
            if state.got_challenge.load(Ordering::SeqCst) {
                break;
            }
            pump_messages(10);
        }
        let challenge = state
            .challenge
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        if !state.got_challenge.load(Ordering::SeqCst) || challenge.is_empty() {
            bail!("PlayReady license challenge missing");
        }

        Ok((
            Self {
                cdm,
                session,
                _callbacks: callbacks,
                _pmp_host: pmp_host,
                pmp_server,
                trusted_input: None,
                _source: None,
                _extension: None,
                _protection: None,
                notify: None,
                notify_state: Arc::new(NotifyState::default()),
                engine: None,
                _protected_engine: None,
                volume: 0.5,
                key_usable: false,
            },
            challenge,
        ))
    }

    pub fn update_license(&mut self, license: &[u8]) -> Result<()> {
        unsafe { self.session.Update(license) }
            .map_err(|e| werr("PlayReady license update failed", e))?;
        for _ in 0..150 {
            let mut statuses: *mut MFMediaKeyStatus = ptr::null_mut();
            let mut count = 0u32;
            let mut usable = false;
            if unsafe { self.session.GetKeyStatuses(&mut statuses, &mut count) }.is_ok() {
                if !statuses.is_null() && count > 0 {
                    let slice = unsafe { std::slice::from_raw_parts(statuses, count as usize) };
                    usable = slice
                        .iter()
                        .any(|s| s.eMediaKeyStatus == MF_MEDIAKEY_STATUS_USABLE);
                }
                if !statuses.is_null() {
                    unsafe { CoTaskMemFree(Some(statuses as *const c_void)) };
                }
            }
            if usable {
                self.key_usable = true;
                return Ok(());
            }
            pump_messages(20);
        }
        bail!("PlayReady key is not usable")
    }

    pub fn open(&mut self, file_url: &str, autoplay: bool, volume: f64) -> Result<()> {
        if !self.key_usable {
            bail!("PlayReady license is not ready");
        }
        let trusted = unsafe { self.cdm.CreateTrustedInput(&[]) }
            .map_err(|e| werr("PlayReady trusted input failed", e))?;
        let resolver = unsafe { MFCreateSourceResolver() }
            .map_err(|e| werr("Media source resolver failed", e))?;
        let url = wide(file_url);
        let mut object_type = MF_OBJECT_INVALID;
        let mut unknown: Option<IUnknown> = None;
        unsafe {
            resolver.CreateObjectFromURL(
                PCWSTR(url.as_ptr()),
                MF_RESOLUTION_MEDIASOURCE.0 as u32,
                None::<&IPropertyStore>,
                &mut object_type,
                &mut unknown,
            )
        }
        .map_err(|e| werr("Protected media file could not be opened", e))?;
        let unknown = unknown.ok_or_else(|| anyhow!("Protected media file could not be opened"))?;
        let inner: IMFMediaSource = unknown
            .cast()
            .map_err(|e| werr("Protected media source is invalid", e))?;

        let source_obj = SourceWrapper {
            inner,
            trusted: trusted.clone(),
            itas: Mutex::new(HashMap::new()),
        };
        source_obj.warm();
        let source: IMFMediaSource = source_obj.into();
        let extension: IMFMediaEngineExtension = EngineExtension {
            source: source.clone(),
            pending: AtomicBool::new(false),
        }
        .into();
        let props = make_protection_props(&self.pmp_server)?;
        let protection: IMFContentProtectionManager = ProtectionManager {
            cdm: self.cdm.clone(),
            props,
        }
        .into();
        let notify_state = Arc::new(NotifyState::default());
        let notify: IMFMediaEngineNotify = EngineNotify {
            state: notify_state.clone(),
        }
        .into();

        let mut attrs = None;
        unsafe { MFCreateAttributes(&mut attrs, 4) }
            .map_err(|e| werr("Protected attributes failed", e))?;
        let attrs = attrs.ok_or_else(|| anyhow!("Protected attributes failed"))?;
        unsafe {
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)
                .map_err(|e| werr("Protected attributes failed", e))?;
            attrs
                .SetUINT32(
                    &MF_MEDIA_ENGINE_CONTENT_PROTECTION_FLAGS,
                    (MF_MEDIA_ENGINE_ENABLE_PROTECTED_CONTENT.0
                        | MF_MEDIA_ENGINE_USE_PMP_FOR_ALL_CONTENT.0) as u32,
                )
                .map_err(|e| werr("Protected attributes failed", e))?;
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_EXTENSION, &extension)
                .map_err(|e| werr("Protected attributes failed", e))?;
        }

        let factory: IMFMediaEngineClassFactory = unsafe {
            CoCreateInstance(
                &windows::Win32::Media::MediaFoundation::CLSID_MFMediaEngineClassFactory,
                None::<&IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(|e| werr("Media engine factory failed", e))?;
        let engine = unsafe { factory.CreateInstance(MF_MEDIA_ENGINE_AUDIOONLY.0 as u32, &attrs) }
            .map_err(|e| werr("Media engine creation failed", e))?;
        let protected_engine: IMFMediaEngineProtectedContent = engine
            .cast()
            .map_err(|e| werr("Protected media engine unavailable", e))?;
        unsafe { protected_engine.SetContentProtectionManager(&protection) }
            .map_err(|e| werr("Protected protection manager was rejected", e))?;
        let volume = volume.clamp(0.0, 1.0);
        unsafe { engine.SetVolume(volume) }
            .map_err(|e| werr("Protected playback volume failed", e))?;
        let source_url = BSTR::from("scaudio://track");
        unsafe { engine.SetSource(&source_url) }
            .map_err(|e| werr("Protected media source was rejected", e))?;

        self.trusted_input = Some(trusted);
        self._source = Some(source);
        self._extension = Some(extension);
        self._protection = Some(protection);
        self.notify = Some(notify);
        self.notify_state = notify_state;
        self.engine = Some(engine);
        self._protected_engine = Some(protected_engine);
        self.volume = volume;
        if autoplay {
            self.start_playback()?;
        } else {
            let engine = self
                .engine
                .as_ref()
                .ok_or_else(|| anyhow!("Protected media engine unavailable"))?;
            unsafe { engine.Pause() }.map_err(|e| werr("Protected playback failed", e))?;
        }
        Ok(())
    }

    /// Starts playback and waits until Media Foundation actually reports a
    /// playing state or advances the clock. The first protected start can be
    /// slower while the PMP/audio pipeline spins up; retrying Play avoids the
    /// "loading finished but nothing plays" first-attempt stall.
    pub fn start_playback(&self) -> Result<()> {
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| anyhow!("Protected media engine unavailable"))?;
        unsafe { engine.Play() }.map_err(|e| werr("Protected playback failed", e))?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            pump_pending_messages();
            if self.notify_state.failed.load(Ordering::SeqCst) {
                return Err(anyhow!(
                    "{}",
                    self.error_text()
                        .unwrap_or_else(|| "PlayReady playback failed".to_string())
                ));
            }
            let position = unsafe { engine.GetCurrentTime() };
            if self.notify_state.playing.load(Ordering::SeqCst) || position > 0.0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(anyhow!("Protected playback did not start"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Starts the protected pipeline silently and pauses it, so the first
    /// real start only needs Play/volume and does not wait on PMP/decrypter
    /// initialization.
    pub fn prestart_muted(&mut self) -> Result<()> {
        self.set_volume(0.0);
        self.start_playback()?;
        self.pause();
        Ok(())
    }

    pub fn pump(&self) {
        pump_pending_messages();
    }

    pub fn seek(&mut self, seconds: f64) -> bool {
        match &self.engine {
            Some(engine) => unsafe { engine.SetCurrentTime(seconds) }.is_ok(),
            None => false,
        }
    }

    pub fn play(&self) {
        if let Some(engine) = &self.engine {
            let _ = unsafe { engine.Play() };
        }
    }

    pub fn pause(&self) {
        if let Some(engine) = &self.engine {
            let _ = unsafe { engine.Pause() };
        }
    }

    pub fn set_volume(&mut self, volume: f64) {
        let volume = volume.clamp(0.0, 1.0);
        self.volume = volume;
        if let Some(engine) = &self.engine {
            let _ = unsafe { engine.SetVolume(volume) };
        }
    }

    pub fn position(&self) -> f64 {
        self.engine
            .as_ref()
            .map(|engine| unsafe { engine.GetCurrentTime() })
            .unwrap_or(0.0)
    }

    pub fn duration(&self) -> f64 {
        self.engine
            .as_ref()
            .map(|engine| unsafe { engine.GetDuration() })
            .unwrap_or(0.0)
    }

    pub fn is_paused(&self) -> bool {
        if self.notify_state.failed.load(Ordering::SeqCst) {
            return false;
        }
        self.engine
            .as_ref()
            .map(|engine| unsafe { engine.IsPaused() }.as_bool())
            .unwrap_or(false)
    }

    pub fn is_finished(&self) -> bool {
        self.notify_state.ended.load(Ordering::SeqCst)
    }

    fn error_text(&self) -> Option<String> {
        if !self.notify_state.failed.load(Ordering::SeqCst) {
            return None;
        }
        let stage = self
            .notify_state
            .error_stage
            .lock()
            .map(|g| *g)
            .unwrap_or(0);
        let code = self.notify_state.error_code.lock().map(|g| *g).unwrap_or(0);
        Some(format!(
            "PlayReady playback error {} (0x{:08x})",
            stage, code as u32
        ))
    }

    pub fn take_error(&self) -> Option<String> {
        self.error_text()
    }

    pub fn shutdown(&mut self) {
        if let Some(engine) = self.engine.take() {
            let _ = unsafe { engine.Shutdown() };
        }
    }
}

impl Drop for PlayReadyEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}
