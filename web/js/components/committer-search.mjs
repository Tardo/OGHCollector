// Copyright Alexandre D. Díaz
import {registerComponent} from 'mirlo';
import SearchDropdown from './search-dropdown.mjs';
import '@scss/components/committer-search.scss';

class CommitterSearch extends SearchDropdown {
  get searchEndpoint() {
    return '/common/odoo/committer/list';
  }

  searchKey(committer) {
    return committer.name;
  }

  createResultItem(committer) {
    const item_container = document.createElement('li');
    const item = document.createElement('a');
    item.classList.add('item');
    item.href = `/committer/${encodeURIComponent(committer.name)}`;
    // Names come from git authors: text, never markup.
    const el_name = document.createElement('div');
    el_name.textContent = committer.name;
    const el_info = document.createElement('div');
    el_info.classList.add('info');
    el_info.textContent = `${committer.total_commits} commits - ${committer.modules_touched} modules`;
    item.append(el_name, el_info);
    item_container.appendChild(item);
    return item_container;
  }
}

registerComponent('committer-search', CommitterSearch);
