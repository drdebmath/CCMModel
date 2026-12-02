// Rust owns the application; this is only the generated-module bootstrap.
// The build id arrives in this module's own URL, set by the page, so the
// manifest is read once per load rather than once here and once there.
const token = new URL(import.meta.url).searchParams.get('v') ?? '';
const suffix = token ? `?v=${encodeURIComponent(token)}` : '';
// The page compares this with the build its worker loads on each run.
globalThis.ccmBuildId = token;
const module = await import(`./wasm/web/ccm_web.js${suffix}`);
await module.default(`./wasm/web/ccm_web_bg.wasm${suffix}`);
// The page (web/app.js) registers its hooks first, then hands every setting to
// the module, so the application starts with the panel's values.
await globalThis.ccmPage?.attach(module);
module.start();
globalThis.ccmPage?.started();
