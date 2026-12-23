//! GNOME desktop proxy. Only save and modify the keys we own. GSettings
//! children inherit their parent's delayed backend, so one apply commits
//! all protocols together. No shell, administrator privileges or PAC secrets.
use super::*;
use std::ffi::{CStr, CString, c_char, c_void};

type Ptr = *mut c_void;
type Key = *const c_char;

#[link(name = "gio-2.0")]
unsafe extern "C" {
    fn g_settings_schema_source_get_default() -> Ptr;
    fn g_settings_schema_source_lookup(source: Ptr, id: Key, recursive: i32) -> Ptr;
    fn g_settings_schema_unref(schema: Ptr);
    fn g_settings_new_full(schema: Ptr, backend: Ptr, path: Key) -> Ptr;
    fn g_settings_get_child(settings: Ptr, name: Key) -> Ptr;
    fn g_settings_delay(settings: Ptr);
    fn g_settings_apply(settings: Ptr);
    fn g_settings_sync();
    fn g_settings_get_user_value(settings: Ptr, key: Key) -> Ptr;
    fn g_settings_get_string(settings: Ptr, key: Key) -> *mut c_char;
    fn g_settings_get_int(settings: Ptr, key: Key) -> i32;
    fn g_settings_get_boolean(settings: Ptr, key: Key) -> i32;
    fn g_settings_is_writable(settings: Ptr, key: Key) -> i32;
    fn g_settings_set_string(settings: Ptr, key: Key, value: Key) -> i32;
    fn g_settings_set_int(settings: Ptr, key: Key, value: i32) -> i32;
    fn g_settings_set_boolean(settings: Ptr, key: Key, value: i32) -> i32;
    fn g_settings_reset(settings: Ptr, key: Key);
    #[cfg(test)]
    fn g_memory_settings_backend_new() -> Ptr;
}
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_unref(object: Ptr);
}
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_free(memory: Ptr);
    fn g_variant_unref(value: Ptr);
}

fn gnome(desktops: &str) -> bool {
    desktops.split(':').any(|d| d.eq_ignore_ascii_case("gnome"))
}

pub(super) fn check_session(port: u16) -> Result<()> {
    ensure!(
        gnome(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()),
        trf!(
            "仅支持 GNOME 桌面自动设置代理。请在当前应用中手动指定 127.0.0.1:{port}",
            "Automatic proxy setup requires GNOME. Set the proxy manually to 127.0.0.1:{port} in your app."
        )
    );
    Ok(())
}

// Restore inherited defaults with reset, instead of pinning their old values.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Field<T> {
    value: T,
    user: bool,
}

impl<T: Eq> Field<T> {
    fn set(&mut self, value: T) {
        if self.value != value {
            self.value = value;
            self.user = true;
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Server {
    host: Field<String>,
    port: Field<u16>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    mode: Field<String>,
    authenticate: Field<bool>,
    servers: [Server; 4],
}

struct Object(Ptr);
impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: each Object owns one non-null GObject reference.
        unsafe { g_object_unref(self.0) }
    }
}

struct Desktop {
    root: Object,
    protocols: [Object; 4],
}
impl Desktop {
    fn open(backend: Option<&Object>) -> Result<Self> {
        // SAFETY: look up the schema first; g_settings_new() on a missing schema
        // aborts the process. Child names and key types follow GNOME's schema.
        unsafe {
            let source = g_settings_schema_source_get_default();
            let missing = tr!(
                "缺少 GNOME 代理设置，请手动使用 127.0.0.1 和设置页的混合代理端口",
                "GNOME proxy settings are unavailable. Use 127.0.0.1 and the mixed port shown in Settings."
            );
            ensure!(!source.is_null(), "{missing}");
            let schema =
                g_settings_schema_source_lookup(source, c"org.gnome.system.proxy".as_ptr(), 1);
            ensure!(!schema.is_null(), "{missing}");
            let raw = g_settings_new_full(
                schema,
                backend.map_or(std::ptr::null_mut(), |b| b.0),
                std::ptr::null(),
            );
            g_settings_schema_unref(schema);
            ensure!(!raw.is_null(), "{missing}");
            let root = Object(raw);
            g_settings_delay(root.0);
            let child = |name: &CStr| -> Result<Object> {
                let raw = g_settings_get_child(root.0, name.as_ptr());
                ensure!(!raw.is_null(), "{missing}");
                Ok(Object(raw))
            };
            let protocols = [
                child(c"http")?,
                child(c"https")?,
                child(c"socks")?,
                child(c"ftp")?,
            ];
            Ok(Self { root, protocols })
        }
    }

    fn snapshot(&self) -> Result<Settings> {
        let server = |s: &Object| -> Result<Server> {
            let host = s.text(c"host")?;
            let port = unsafe { g_settings_get_int(s.0, c"port".as_ptr()) };
            Ok(Server {
                host,
                port: s.field(
                    c"port",
                    u16::try_from(port)
                        .context(tr!("GNOME 代理端口无效", "Invalid GNOME proxy port"))?,
                ),
            })
        };
        let [http, https, socks, ftp] = &self.protocols;
        let auth = c"use-authentication";
        Ok(Settings {
            mode: self.root.text(c"mode")?,
            authenticate: http.field(auth, unsafe {
                g_settings_get_boolean(http.0, auth.as_ptr()) != 0
            }),
            servers: [server(http)?, server(https)?, server(socks)?, server(ftp)?],
        })
    }

    fn commit(before: &Settings, after: &Settings, backend: Option<&Object>) -> Result<()> {
        let staged = Self::open(backend)?;
        ensure!(staged.snapshot()? == *before, proxy_changed());
        // Dropping an unapplied delayed backend discards all staged changes.
        staged.root.write_text(c"mode", &before.mode, &after.mode)?;
        let http = &staged.protocols[0];
        http.write(
            c"use-authentication",
            &before.authenticate,
            &after.authenticate,
            |key| unsafe { g_settings_set_boolean(http.0, key, after.authenticate.value.into()) },
        )?;
        for ((p, old), new) in staged
            .protocols
            .iter()
            .zip(&before.servers)
            .zip(&after.servers)
        {
            p.write_text(c"host", &old.host, &new.host)?;
            p.write(c"port", &old.port, &new.port, |key| unsafe {
                g_settings_set_int(p.0, key, new.port.value.into())
            })?;
        }
        // Read independently of the delayed writes just before applying.
        ensure!(Self::open(backend)?.snapshot()? == *before, proxy_changed());
        unsafe {
            g_settings_apply(staged.root.0);
            g_settings_sync();
        }
        Ok(())
    }
}

impl Object {
    fn field<T>(&self, key: &CStr, value: T) -> Field<T> {
        let v = unsafe { g_settings_get_user_value(self.0, key.as_ptr()) };
        let user = !v.is_null();
        if user {
            unsafe { g_variant_unref(v) };
        }
        Field { value, user }
    }

    fn text(&self, key: &CStr) -> Result<Field<String>> {
        // SAFETY: GIO returns an owned, NUL-terminated UTF-8 string.
        unsafe {
            let p = g_settings_get_string(self.0, key.as_ptr());
            ensure!(
                !p.is_null(),
                tr!(
                    "无法读取 GNOME 代理设置",
                    "Could not read GNOME proxy settings"
                )
            );
            let value = CStr::from_ptr(p).to_owned();
            g_free(p.cast());
            Ok(self.field(key, value.into_string()?))
        }
    }

    fn write<T: Eq>(
        &self,
        key: &CStr,
        old: &Field<T>,
        new: &Field<T>,
        set: impl FnOnce(Key) -> i32,
    ) -> Result<()> {
        if old == new {
            return Ok(());
        }
        let k = key.as_ptr();
        ensure!(
            unsafe { g_settings_is_writable(self.0, k) } != 0,
            tr!("GNOME 代理设置已锁定", "GNOME proxy settings are locked")
        );
        if new.user {
            ensure!(
                set(k) != 0,
                tr!(
                    "GNOME 拒绝修改代理设置",
                    "GNOME denied the proxy settings change"
                )
            );
        } else {
            unsafe { g_settings_reset(self.0, k) };
        }
        Ok(())
    }

    fn write_text(&self, key: &CStr, old: &Field<String>, new: &Field<String>) -> Result<()> {
        let value = CString::new(new.value.as_str())?;
        self.write(key, old, new, |k| unsafe {
            g_settings_set_string(self.0, k, value.as_ptr())
        })
    }
}

impl Settings {
    pub(super) fn references(&self, port: u16) -> Result<bool> {
        Self::read(Some(self))?.references_port(port)
    }

    fn references_port(&self, port: u16) -> Result<bool> {
        match self.mode.value.as_str() {
            "none" => return Ok(false),
            "manual" => (),
            _ => bail!(tr!(
                "存在自动配置或未知代理模式，无法确定代理目标",
                "Automatic configuration or an unknown proxy mode prevents detection of the proxy destination"
            )),
        }
        for p in &self.servers {
            if p.port.value == port && !p.host.value.is_empty() && local_host(&p.host.value)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
impl Proxy for Settings {
    fn read(_: Option<&Self>) -> Result<Self> {
        Desktop::open(None)?.snapshot()
    }

    fn local(&self, port: u16) -> Self {
        let mut next = self.clone();
        next.mode.set("manual".into());
        next.authenticate.set(false);
        for p in &mut next.servers[..3] {
            p.host.set("127.0.0.1".into());
            p.port.set(port);
        }
        // An old FTP override would take precedence over our SOCKS proxy.
        next.servers[3].host.set(String::new());
        next
    }

    fn replace(&self, next: &Self) -> Result<()> {
        Desktop::commit(self, next, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognize_gnome_sessions_only() {
        assert!(gnome("ubuntu:GNOME"));
        assert!(gnome("gnome"));
        assert!(!gnome("KDE"));
        assert!(!gnome(""));
    }

    #[test]
    fn isolated_proxy_roundtrip() -> Result<()> {
        // Always supply a new memory backend, never the session backend.
        let raw = unsafe { g_memory_settings_backend_new() };
        ensure!(!raw.is_null(), "memory backend unavailable");
        let memory = Object(raw);
        let backend = Some(&memory);
        let read = || Desktop::open(backend)?.snapshot();
        let defaults = read()?;
        let mut original = defaults.clone();
        original.mode.set("auto".into());
        original.authenticate.set(true);
        original.servers[3].host.set("proxy.example".into());
        Desktop::commit(&defaults, &original, backend)?;
        assert!(read()? == original);
        assert!(original.references_port(7890).is_err());
        let local = original.local(7890);
        Desktop::commit(&original, &local, backend)?;
        assert!(read()? == local);
        assert!(read()?.references_port(7890)?);
        let mut external = local.clone();
        external.servers[0].port.set(9000);
        Desktop::commit(&local, &external, backend)?;
        assert!(external.references_port(7890)?);
        assert!(Desktop::commit(&local, &original, backend).is_err());
        assert!(read()? == external);
        let mut invalid = external.clone();
        invalid.mode.set("none".into());
        invalid.servers[2].host.set("invalid\0host".into());
        assert!(Desktop::commit(&external, &invalid, backend).is_err());
        assert!(read()? == external);
        Desktop::commit(&external, &original, backend)?;
        assert!(read()? == original);
        Desktop::commit(&original, &defaults, backend)?;
        assert!(read()? == defaults);
        Ok(())
    }
}
