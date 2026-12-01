import {
  BookOpen,
  FileText,
  LogIn,
  LogOut,
  Monitor,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  RefreshCw,
  Settings,
  Sun,
  UserCheck
} from 'lucide-react';
import type { AuthStatus, NavTab, StorageMode } from '../types';

interface SidebarProps {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  collapsed: boolean;
  onToggleCollapse: () => void;
  courseCount: number;
  fileCount: number;
  authStatus: AuthStatus;
  authBusy: boolean;
  onLogin: (switchAccount: boolean) => void;
  onCheckAuth: () => void;
  onLogout: () => void;
  theme: 'system' | 'light' | 'dark';
  onCycleTheme: () => void;
  storageMode: StorageMode;
  appVersion: string;
  taskRunning: boolean;
}

export function Sidebar({
  activeTab,
  onSelectTab,
  collapsed,
  onToggleCollapse,
  courseCount,
  fileCount,
  authStatus,
  authBusy,
  onLogin,
  onCheckAuth,
  onLogout,
  theme,
  onCycleTheme,
  storageMode,
  appVersion,
  taskRunning
}: SidebarProps) {
  const navItems: { id: NavTab; label: string; icon: typeof RefreshCw; badge?: number }[] = [
    { id: 'sync', label: '同步总览', icon: RefreshCw },
    { id: 'courses', label: '课程库', icon: BookOpen, badge: courseCount > 0 ? courseCount : undefined },
    { id: 'reader', label: '文本阅读', icon: FileText, badge: fileCount > 0 ? fileCount : undefined },
    { id: 'settings', label: '设置', icon: Settings }
  ];

  const themeLabel = theme === 'system' ? '自动' : theme === 'light' ? '浅色' : '深色';
  const ThemeIcon = theme === 'system' ? Monitor : theme === 'light' ? Sun : Moon;

  return (
    <aside className={`sidebar ${collapsed ? 'collapsed' : ''}`} aria-label="应用侧边栏">
      <div className="brand-bar">
        <div className="brand">
          <div className="brand-icon" aria-hidden="true" title="SCUT 课次转写台">
            <svg viewBox="0 0 36 36" fill="none">
              <defs>
                <linearGradient id="appleBlueBg" x1="0" y1="0" x2="0" y2="36" gradientUnits="userSpaceOnUse">
                  <stop stopColor="#35A2FF" />
                  <stop offset="1" stopColor="#0066EC" />
                </linearGradient>
                <linearGradient id="appleBadgeBg" x1="0" y1="14" x2="0" y2="27" gradientUnits="userSpaceOnUse">
                  <stop stopColor="#268BFF" />
                  <stop offset="1" stopColor="#005CE6" />
                </linearGradient>
              </defs>
              <rect width="36" height="36" rx="8.5" fill="url(#appleBlueBg)" />
              <rect x="12.2" y="7.5" width="16.5" height="21" rx="4.2" fill="#FFFFFF" fillOpacity="0.96" />
              <rect x="15.8" y="12.2" width="9.8" height="2" rx="1" fill="#007AFF" />
              <rect x="15.8" y="16.2" width="9.8" height="2" rx="1" fill="#A5C3E6" />
              <rect x="15.8" y="20.2" width="7.2" height="2" rx="1" fill="#A5C3E6" />
              <rect x="6.5" y="14.2" width="11.2" height="11.2" rx="3.4" fill="url(#appleBadgeBg)" stroke="rgba(255,255,255,0.45)" strokeWidth="0.6" />
              <rect x="8.8" y="18.1" width="1.3" height="3.4" rx="0.65" fill="#FFFFFF" />
              <rect x="10.8" y="16.3" width="1.3" height="7" rx="0.65" fill="#FFFFFF" />
              <rect x="12.8" y="17.3" width="1.3" height="5" rx="0.65" fill="#FFFFFF" />
              <rect x="14.8" y="18.5" width="1.3" height="2.6" rx="0.65" fill="#FFFFFF" />
            </svg>
          </div>
          {!collapsed && (
            <div className="brand-copy">
              <span className="brand-title">SCUT 课次转写台</span>
              <span className="brand-sub">百步梯学堂</span>
            </div>
          )}
        </div>

        <button
          type="button"
          className="icon-btn-subtle sidebar-toggle-btn"
          onClick={onToggleCollapse}
          title={collapsed ? '展开侧边栏 (Ctrl+B)' : '收起侧边栏 (Ctrl+B)'}
          aria-label={collapsed ? '展开侧边栏' : '收起侧边栏'}
        >
          {collapsed ? <PanelLeftOpen size={15} /> : <PanelLeftClose size={15} />}
        </button>
      </div>

      {!collapsed && <div className="nav-section-label">工作台</div>}
      <nav className="nav-list" aria-label="主导航">
        {navItems.map((item) => {
          const Icon = item.icon;
          const active = activeTab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              className={`nav-item ${active ? 'active' : ''}`}
              onClick={() => onSelectTab(item.id)}
              title={
                collapsed
                  ? item.badge !== undefined
                    ? `${item.label} (${item.badge})`
                    : item.label
                  : undefined
              }
            >
              <Icon
                size={16.5}
                strokeWidth={2}
                className={`nav-icon ${item.id === 'sync' && taskRunning ? 'spin' : ''}`}
              />
              {!collapsed && <span className="nav-label">{item.label}</span>}
              {!collapsed && item.badge !== undefined && (
                <span className="nav-badge">{item.badge}</span>
              )}
              {collapsed && item.badge !== undefined && <span className="nav-dot-mini" />}
            </button>
          );
        })}
      </nav>

      <div className="sidebar-footer">
        {collapsed ? (
          <div className="collapsed-footer">
            <button
              type="button"
              className="auth-avatar-btn"
              data-state={authStatus.state}
              title={
                authStatus.loggedIn
                  ? `${authStatus.message}（点击展开侧边栏管理账号）`
                  : `${authStatus.message}（点击登录百步梯学堂）`
              }
              onClick={() => (authStatus.loggedIn ? onToggleCollapse() : onLogin(false))}
            >
              <div className="auth-avatar" aria-hidden="true">
                <span>梯</span>
                <span className="auth-dot" />
              </div>
            </button>
            <button
              type="button"
              className="icon-btn-subtle"
              onClick={onCycleTheme}
              title={`切换外观（当前：${themeLabel}）`}
            >
              <ThemeIcon size={15} />
            </button>
          </div>
        ) : (
          <>
            <div className="auth-card" data-state={authStatus.state}>
              <div className="auth-card-head">
                <div className="auth-avatar" aria-hidden="true">
                  <span>梯</span>
                  <span className="auth-dot" />
                </div>
                <div className="auth-identity">
                  <span className="auth-title">
                    {authStatus.loggedIn
                      ? '已登录百步梯'
                      : authStatus.state === 'logging_in'
                        ? '正在认证'
                        : authStatus.state === 'checking' || authStatus.state === 'unknown'
                          ? '检查会话中'
                          : '未登录账号'}
                  </span>
                  <span className="auth-desc" title={authStatus.message}>
                    {authStatus.message}
                  </span>
                </div>
                <button
                  type="button"
                  className="icon-btn-subtle"
                  title="重新检测登录态"
                  disabled={authBusy}
                  onClick={onCheckAuth}
                >
                  <RefreshCw size={13} className={authBusy ? 'spin' : ''} />
                </button>
              </div>

              {authStatus.loggedIn ? (
                <div className="auth-actions">
                  <button
                    type="button"
                    className="btn-xs secondary"
                    disabled={authBusy || taskRunning}
                    onClick={() => onLogin(true)}
                  >
                    <UserCheck size={13} />
                    <span>切换账号</span>
                  </button>
                  <button
                    type="button"
                    className="btn-xs ghost"
                    disabled={authBusy || taskRunning}
                    onClick={onLogout}
                  >
                    <LogOut size={13} />
                    <span>退出</span>
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="btn-xs primary full"
                  disabled={authBusy}
                  onClick={() => onLogin(false)}
                >
                  <LogIn size={13} />
                  <span>{authStatus.state === 'logging_in' ? '切换到登录窗' : '登录百步梯学堂'}</span>
                </button>
              )}
            </div>

            <div className="sidebar-meta">
              <button
                type="button"
                className="meta-pill"
                onClick={onCycleTheme}
                title="点击切换外观（跟随系统 / 浅色 / 深色）"
              >
                <ThemeIcon size={12.5} />
                <span>{themeLabel}</span>
              </button>
              <span
                className="meta-version"
                title={
                  storageMode === 'portable'
                    ? '绿色便携模式：数据保存在程序同级目录'
                    : '本地模式：配置保存在系统应用目录'
                }
              >
                {storageMode === 'portable' ? '便携模式' : '本地模式'} · {appVersion}
              </span>
            </div>
          </>
        )}
      </div>
    </aside>
  );
}
