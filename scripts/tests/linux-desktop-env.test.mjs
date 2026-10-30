import assert from 'node:assert/strict';
import test from 'node:test';
import {nativeDesktopEnvironment} from '../linux-desktop-env.mjs';

test('an editor terminal uses host GTK and schemas while retaining the desktop session', () => {
  const inherited = {
    GSETTINGS_SCHEMA_DIR: '/home/person/snap/code/274/.local/share/glib-2.0/schemas',
    GTK_EXE_PREFIX: '/snap/code/274/usr',
    GTK_IM_MODULE_FILE: '/home/person/snap/code/common/.cache/immodules/cache',
    GIO_MODULE_DIR: '/home/person/snap/code/common/.cache/gio-modules',
    XDG_DATA_DIRS: '/home/person/snap/code/274/.local/share:/snap/code/274/usr/share:/usr/share/ubuntu:/usr/local/share:/usr/share:/var/lib/snapd/desktop',
    GTK_PATH: '/snap/code/274/usr/lib/gtk-3.0:/opt/user/gtk',
    LD_LIBRARY_PATH: '/opt/rocm/lib:/var/lib/snapd/snap/code/274/lib:/usr/local/lib',
    WAYLAND_DISPLAY: 'wayland-0', DISPLAY: ':0', XAUTHORITY: '/run/user/1000/auth',
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/run/user/1000/bus', GTK_MODULES: 'gail:atk-bridge',
    XDG_DATA_HOME: '/home/person/.local/share', XDG_CONFIG_HOME: '/home/person/.config',
  };
  const original = {...inherited};
  const {env, adjusted} = nativeDesktopEnvironment(inherited, 'linux');
  for (const key of ['GSETTINGS_SCHEMA_DIR', 'GTK_EXE_PREFIX', 'GTK_IM_MODULE_FILE', 'GIO_MODULE_DIR']) assert.equal(env[key], undefined);
  assert.equal(env.XDG_DATA_DIRS, '/usr/share/ubuntu:/usr/local/share:/usr/share:/var/lib/snapd/desktop');
  assert.equal(env.GTK_PATH, '/opt/user/gtk');
  assert.equal(env.LD_LIBRARY_PATH, '/opt/rocm/lib:/usr/local/lib');
  for (const key of ['WAYLAND_DISPLAY','DISPLAY','XAUTHORITY','DBUS_SESSION_BUS_ADDRESS','GTK_MODULES','XDG_DATA_HOME','XDG_CONFIG_HOME']) assert.equal(env[key], inherited[key]);
  assert(adjusted.length > 0);
  assert.deepEqual(inherited, original);
});
test('native custom schemas and non-Snap library paths are preserved', () => {
  const env = {GSETTINGS_SCHEMA_DIR:'/opt/application/schemas', GTK_PATH:'/home/person/gtk', LD_LIBRARY_PATH:'/opt/rocm/lib', XDG_DATA_DIRS:'/usr/share:/var/lib/snapd/desktop'};
  assert.deepEqual(nativeDesktopEnvironment(env, 'linux'), {env, adjusted:[]});
});
test('an entirely foreign search path is removed to use the native default', () => {
  const {env} = nativeDesktopEnvironment({GTK_PATH:'/snap/editor/current/lib', XDG_DATA_DIRS:'/snap/editor/42/usr/share'}, 'linux');
  assert.equal(env.GTK_PATH, undefined);
  assert.equal(env.XDG_DATA_DIRS, undefined);
});
test('Windows and macOS launch environments are unchanged', () => {
  const env = {GSETTINGS_SCHEMA_DIR:'/snap/editor/current/share', PATH:'original'};
  for (const platform of ['darwin','win32']) assert.deepEqual(nativeDesktopEnvironment(env, platform), {env, adjusted:[]});
});
