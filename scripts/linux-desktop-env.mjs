/** Native GTK must not mix an editor's Snap runtime with the host's GNOME schemas. */
const snapRuntimePath = value => /(?:^|\/)snap\/[^/]+\/(?:\d+|current|common)(?:\/|$)/.test(value);
const singlePaths = [
  'GSETTINGS_SCHEMA_DIR', 'GIO_MODULE_DIR', 'GTK_EXE_PREFIX', 'GTK_DATA_PREFIX',
  'GTK_IM_MODULE_FILE', 'GDK_PIXBUF_MODULE_FILE', 'GDK_PIXBUF_MODULEDIR',
];
const searchPaths = ['XDG_DATA_DIRS', 'GTK_PATH', 'GIO_EXTRA_MODULES', 'LD_LIBRARY_PATH'];

export function nativeDesktopEnvironment(inherited, platform = process.platform) {
  const env = {...inherited};
  const adjusted = [];
  if (platform !== 'linux') return {env, adjusted};
  for (const key of singlePaths) {
    if (typeof env[key] === 'string' && snapRuntimePath(env[key])) {
      delete env[key];
      adjusted.push(key);
    }
  }
  for (const key of searchPaths) {
    if (typeof env[key] !== 'string') continue;
    const entries = env[key].split(':');
    if (!entries.some(snapRuntimePath)) continue;
    const retained = entries.filter(entry => !snapRuntimePath(entry)).join(':');
    if (retained) env[key] = retained;
    else delete env[key];
    adjusted.push(key);
  }
  return {env, adjusted};
}
