// Copyright 2026 Alexandre D. Díaz
// Doodba project search (palette tab, only with `projects_enabled`): matches
// the repository, organization and the instances (prod/demo URLs, database).
import {registerComponent} from 'mirlo';
import SearchDropdown from './search-dropdown.mjs';
import '@scss/components/committer-search.scss';

class ProjectSearch extends SearchDropdown {
  get searchEndpoint() {
    return '/common/doodba/project/list';
  }

  searchKey(project) {
    return [
      project.repository,
      project.org_name,
      project.prod_url,
      project.demo_url,
      project.db,
    ]
      .filter(Boolean)
      .join(' ');
  }

  createResultItem(project) {
    const version = `${project.version_odoo / 10}.0`;
    const item_container = document.createElement('li');
    const item = document.createElement('a');
    item.classList.add('item');
    item.href = `/project/${encodeURIComponent(project.org_name)}/${encodeURIComponent(project.repository)}/${version}`;
    const el_name = document.createElement('div');
    el_name.textContent = project.repository;
    const el_info = document.createElement('div');
    el_info.classList.add('info');
    el_info.textContent = [
      `${project.org_name.toUpperCase()}: ${version}`,
      project.prod_url,
      project.demo_url,
    ]
      .filter(Boolean)
      .join(' - ');
    item.append(el_name, el_info);
    item_container.appendChild(item);
    return item_container;
  }
}

registerComponent('project-search', ProjectSearch);
