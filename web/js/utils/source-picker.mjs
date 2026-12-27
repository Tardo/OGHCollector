// Copyright 2026 Alexandre D. Díaz
// What the migration plan and the dependency resolver work on: a pack of this
// browser (`?pack=<id>`) or a Doodba project (`?project=<org>/<repo>/<version>`).
import {withWorkspace} from '@app/utils/workspace';
import {getPacks} from './favorites-store.mjs';
import {t} from './i18n.mjs';

// Links per group: there can be hundreds, and the search finds the rest.
const SHOWN = 24;

async function getJSON(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(t('Server responded with {0}', res.status));
  return res.json();
}

function packSource(pack) {
  return {
    name: pack.name,
    version: pack.odoo_version,
    load: async () => ({
      modules: [...new Set(pack.modules.map(m => m.technical_name))],
      wildcards: pack.wildcards ?? {},
    }),
  };
}

function projectSource(project) {
  const [org, repo, version] = project.split('/');
  const path = [org, repo, version].map(encodeURIComponent).join('/');
  return {
    name: `${org}/${repo}`,
    version,
    load: async () => {
      const {modules, whole_repos} = await getJSON(`/project/${path}/addons`);
      return {
        modules,
        wildcards: Object.fromEntries(whole_repos.map(name => [name, ['*']])),
      };
    },
  };
}

// The source in the URL: {name, version, load() -> {modules, wildcards}}.
// undefined without one, null for a pack this browser hasn't.
export function pickedSource() {
  const params = new URLSearchParams(window.location.search);
  const project = params.get('project');
  if (project?.split('/').length === 3) return projectSource(project);
  const id = params.get('pack');
  if (!id) return undefined;
  const pack = getPacks().find(p => p.id === id && p.odoo_version);
  return pack ? packSource(pack) : null;
}

function packItems() {
  return getPacks()
    .filter(p => p.odoo_version && p.modules.length)
    .reverse()
    .map(pack => ({
      param: `pack=${encodeURIComponent(pack.id)}`,
      name: pack.name,
      about: `Odoo ${pack.odoo_version} · ${t('{0} modules', pack.modules.length)}`,
      search: `${pack.name} ${pack.odoo_version}`.toLowerCase(),
    }));
}

async function projectItems() {
  const projects = await getJSON(withWorkspace('/common/doodba/project/list'));
  return projects.map(p => {
    const version = `${p.version_odoo / 10}.0`;
    const path = `${p.org_name}/${p.repository}/${version}`;
    return {
      param: `project=${encodeURIComponent(path)}`,
      name: p.repository,
      about: `Odoo ${version} · ${p.org_name}`,
      search: [path, p.prod_url, p.demo_url, p.db].join(' ').toLowerCase(),
    };
  });
}

// Fills partials/source_picker.html (`byId` = the component's queryId). `query`
// gives what else goes in a link, when it's clicked.
export async function fillSourcePicker(byId, path, query = () => '') {
  const search = byId('source_picker_search');
  const groups = [
    {el: byId('source_picker_packs'), items: packItems()},
    // Only in the page with `projects_enabled`.
    {el: byId('source_picker_projects'), items: []},
  ].filter(({el}) => el);

  const render = () => {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    for (const {el, items} of groups) {
      const found = items.filter(item =>
        words.every(word => item.search.includes(word)),
      );
      el.querySelector('ul').replaceChildren(
        ...found.slice(0, SHOWN).map(item => {
          const link = document.createElement('a');
          link.href = `${path}?${item.param}`;
          link.addEventListener('click', () => {
            link.href = `${path}?${item.param}${query()}`;
          });
          const name = document.createElement('strong');
          name.textContent = item.name;
          const about = document.createElement('span');
          about.textContent = item.about;
          link.append(name, about);
          const row = document.createElement('li');
          row.appendChild(link);
          return row;
        }),
      );
      const more = el.querySelector('.source-picker-more');
      if (found.length > SHOWN) {
        more.textContent = t(
          '{0} more: type to find them.',
          found.length - SHOWN,
        );
      } else {
        more.textContent =
          items.length && !found.length ? t('No matches.') : '';
      }
      el.querySelector('.source-picker-empty')?.toggleAttribute(
        'hidden',
        items.length > 0,
      );
    }
  };
  search.addEventListener('input', render);
  // The page can't see this is a text box (shadow DOM) and would open its search.
  search.addEventListener('keydown', ev => {
    if (!ev.ctrlKey && !ev.metaKey) ev.stopPropagation();
  });
  render();
  if (groups[1]) {
    try {
      groups[1].items = await projectItems();
    } catch (err) {
      console.error('Failed to load the projects:', err);
    }
    render();
  }
}
