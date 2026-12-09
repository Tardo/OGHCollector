// The inline search fetches this list only after modules.mjs and its chunks load:
// start it now. URL must match withWorkspace() (utils/workspace.mjs) byte for byte,
// or the list downloads twice.
{
  const link = document.createElement('link');
  link.rel = 'preload';
  link.as = 'fetch';
  link.crossOrigin = 'anonymous';
  link.href = '/common/odoo/module/list?ws=' + (document.cookie.match(/(?:^|;\s*)workspace=([^;]*)/)?.[1] ?? '');
  document.head.append(link);
}
