// Copyright Alexandre D. Díaz
import * as bootstrap from 'bootstrap/dist/js/bootstrap.bundle.js';
import '@app/components/module-search';
import '@app/components/committer-search';
import '@app/components/project-search';
import '@app/utils/build-id';
import '@app/components/shell';
import '@scss/main.scss';

// `<a data-click="id">` clicks element `id` (e.g. a tab button): no inline
// `onclick`, which the Content-Security-Policy refuses.
document.addEventListener('click', ev => {
  const link = ev.target.closest?.('[data-click]');
  if (link) {
    ev.preventDefault();
    document.getElementById(link.dataset.click)?.click();
  }
});

window.bootstrap = bootstrap;

// The "?" of the sidebar links. On body: the sidebar would clip it.
new bootstrap.Tooltip(document.body, {
  selector: '.app-nav-help',
  placement: 'right',
  trigger: 'hover focus',
});
