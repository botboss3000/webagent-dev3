// The sidebar's fixed pages: the administrators' list (opened by the Administrator row, agent-nav.js)
// and the pages pinned above the account row.
export const ADMIN_PAGES = [
  { iconName: 'grid', label: 'Dashboard', href: '#/admin/dashboard' },
  { iconName: 'users', label: 'Users', href: '#/admin/users' },
  { iconName: 'message', label: 'Messages', href: '#/admin/messages' },
  { iconName: 'shield', label: 'User policies', href: '#/admin/user-policies' },
  { iconName: 'lock', label: 'Page access', href: '#/admin/page-access' },
  { iconName: 'cpu', label: 'Model Catalog', href: '#/admin/model-catalog' },
  { iconName: 'box', label: 'Modules', href: '#/admin/modules' },
  { iconName: 'puzzle', label: 'Ability configuration', href: '#/admin/ability-configuration' },
  { iconName: 'zap', label: 'Functions', href: '#/admin/functions' },
  { iconName: 'gauge', label: 'Capacity', href: '#/admin/capacity' },
  { iconName: 'list', label: 'Actions', href: '#/admin/actions' },
  { iconName: 'list', label: 'Issues', href: '#/admin/issues' },
  { iconName: 'gauge', label: 'Performance tracker', href: '#/admin/performance' },
  { iconName: 'settings', label: 'Settings', href: '#/admin/settings' },
  { iconName: 'search', label: 'All settings', href: '#/admin/all-settings' },
  { iconName: 'folder', label: 'File manager', href: '#/admin/file-manager' },
  { iconName: 'hammer', label: 'Builds', href: '#/admin/builds' },
  { iconName: 'chart', label: 'Session metrics', href: '#/session-metrics' },
  { iconName: 'layers', label: 'Components', href: '#/admin/components' },
];

export const PINNED_PAGES = [
  { iconName: 'book', label: 'Wiki', href: '#/wiki' },
  { iconName: 'tag', label: 'Plans', href: '#/plans' },
  { iconName: 'bell', label: 'Notifications', href: '#/notifications' },
];
