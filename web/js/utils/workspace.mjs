// Copyright Alexandre D. Díaz

// Workspace-filtered JSON (search lists, versions...) is browser-cached for
// `cache_ttl` under one URL, and browsers don't reliably key that cache on
// `Vary: Cookie`: the workspace goes into the URL so switching it fetches
// the new lists. The server ignores `ws` (it reads the cookie).
// pages/modules.html preloads the module list with this same URL: keep them in step.
export function withWorkspace(url) {
  const ws = document.cookie.match(/(?:^|;\s*)workspace=([^;]*)/)?.[1] ?? '';
  return `${url}${url.includes('?') ? '&' : '?'}ws=${ws}`;
}
