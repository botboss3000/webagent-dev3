// The sidebar's fixed pages: the administrators' list (opened by the Administrator row, agent-nav.js)
// and the pages pinned above the account row.
export const ADMIN_PAGES = [
  { iconName: 'grid', label: 'Dashboard', href: '#/admin/dashboard' },
  { iconName: 'users', label: 'Users', href: '#/admin/users' },
  { iconName: 'cpu', label: 'Model Catalog', href: '#/admin/model-catalog' },
  { iconName: 'hammer', label: 'Builds', href: '#/admin/builds' },
  { iconName: 'folder', label: 'File Manager', href: '#/admin/file-manager' },
  { iconName: 'layers', label: 'Components', href: '#/admin/components' },
  { iconName: 'list', label: 'Issues & Requests', href: '#/admin/issues' },
  { iconName: 'gauge', label: 'Performance Tracker', href: '#/admin/performance' },
  { iconName: 'puzzle', label: 'Ability Configuration', href: '#/admin/ability-configuration' },
  { iconName: 'message', label: 'Messages', href: '#/admin/messages' },
  { iconName: 'shield', label: 'User Policies', href: '#/admin/user-policies' },
  { iconName: 'lock', label: 'Page Access', href: '#/admin/page-access' },
  { iconName: 'box', label: 'Modules', href: '#/admin/modules' },
  { iconName: 'zap', label: 'Functions', href: '#/admin/functions' },
  { iconName: 'gauge', label: 'Capacity', href: '#/admin/capacity' },
  { iconName: 'list', label: 'Actions', href: '#/admin/actions' },
  { iconName: 'settings', label: 'Settings', href: '#/admin/settings' },
  { iconName: 'search', label: 'All Settings', href: '#/admin/all-settings' },
  { iconName: 'chart', label: 'Session Metrics', href: '#/session-metrics' },
];

export const PINNED_PAGES = [
  { iconName: 'book', label: 'Wiki', href: '#/wiki' },
  { iconName: 'tag', label: 'Plans', href: '#/plans' },
  { iconName: 'bell', label: 'Notifications', href: '#/notifications' },
];
