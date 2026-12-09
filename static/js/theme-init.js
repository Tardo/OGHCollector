// Applied before first paint so dev-only UI / theme / sidebar never flash wrong.
// A file, not inline: the Content-Security-Policy allows no inline script.
document.documentElement.dataset.mode = localStorage.getItem('ommd_mode') || 'user';
document.documentElement.dataset.sidebar = localStorage.getItem('ommd_sidebar') || 'expanded';
// Auto (no saved choice): light by day, dark by night on the visitor's clock; global, main.mjs reuses it
function ommdAutoTheme() {
  const hour = new Date().getHours();
  return hour >= 8 && hour < 20 ? 'light' : 'dark';
}
document.documentElement.dataset.bsTheme = localStorage.getItem('ommd_theme') || ommdAutoTheme();
