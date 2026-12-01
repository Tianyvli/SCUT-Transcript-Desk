import { useCallback, useEffect, useState } from 'react';
import { api } from './api';
import { CoursesView } from './components/CoursesView';
import { ReaderView } from './components/ReaderView';
import { SettingsView } from './components/SettingsView';
import { Sidebar } from './components/Sidebar';
import { SyncView } from './components/SyncView';
import type {
  AppConfig,
  AuthStatus,
  BootstrapInfo,
  CourseSession,
  ExportedFileEntry,
  NavTab,
  SyncLogPayload,
  SyncProgressPayload,
  TranscriptDocument
} from './types';

const INITIAL_PROGRESS: SyncProgressPayload = {
  running: false,
  phase: 'idle',
  current: 0,
  total: 0,
  message: '',
  stats: {
    scannedDays: 0,
    totalDays: 0,
    courseCount: 0,
    writtenCount: 0,
    unchangedCount: 0,
    emptyCount: 0,
    failedCount: 0
  }
};

function applyThemeToDom(theme: AppConfig['theme']) {
  const root = document.documentElement;
  if (theme === 'system') {
    const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
    root.dataset.theme = prefersDark ? 'dark' : 'light';
  } else {
    root.dataset.theme = theme;
  }
}

export function App() {
  const [bootstrap, setBootstrap] = useState<BootstrapInfo | null>(null);
  const [activeTab, setActiveTab] = useState<NavTab>('sync');
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [authStatus, setAuthStatus] = useState<AuthStatus>({
    state: 'checking',
    loggedIn: false,
    message: '正在检查本地登录态...'
  });
  const [authBusy, setAuthBusy] = useState(false);

  const [startDate, setStartDate] = useState('');
  const [endDate, setEndDate] = useState('');

  const [progress, setProgress] = useState<SyncProgressPayload>(INITIAL_PROGRESS);
  const [logs, setLogs] = useState<SyncLogPayload[]>([]);

  const [courses, setCourses] = useState<CourseSession[]>([]);
  const [files, setFiles] = useState<ExportedFileEntry[]>([]);
  const [activeFilePath, setActiveFilePath] = useState<string | null>(null);
  const [activeDoc, setActiveDoc] = useState<TranscriptDocument | null>(null);
  const [loadingDoc, setLoadingDoc] = useState(false);

  const [toast, setToast] = useState<string | null>(null);

  const notify = useCallback((message: string) => {
    setToast(message);
    window.setTimeout(() => {
      setToast((prev) => (prev === message ? null : prev));
    }, 3200);
  }, []);

  const refreshFiles = useCallback(async () => {
    try {
      const list = await api.listExportedFiles();
      setFiles(list);
      setActiveFilePath((prev) => {
        if (prev && list.some((f) => f.relativePath === prev)) return prev;
        return list[0]?.relativePath ?? null;
      });
    } catch (err) {
      notify(`读取输出目录失败：${String(err)}`);
    }
  }, [notify]);

  const refreshCachedCourses = useCallback(async () => {
    try {
      const list = await api.getCachedCourses();
      setCourses(list);
    } catch {
      // ignore if not scanned yet
    }
  }, []);

  useEffect(() => {
    let mounted = true;

    (async () => {
      try {
        const info = await api.getBootstrapInfo();
        if (!mounted) return;
        setBootstrap(info);
        setStartDate(info.config.startDate);
        setEndDate(info.config.endDate || info.today);
        setSidebarCollapsed(Boolean(info.config.sidebarCollapsed));
        applyThemeToDom(info.config.theme);

        // Load exported files and cached course library right away (works offline!)
        refreshFiles();
        refreshCachedCourses();

        // Check existing cookies (no popup on launch, silent probe only)
        setAuthBusy(true);
        const status = await api.checkAuth(false);
        if (mounted) setAuthStatus(status);
      } catch (err) {
        if (mounted) notify(`初始化失败：${String(err)}`);
      } finally {
        if (mounted) setAuthBusy(false);
      }
    })();

    const unlistenPromises = [
      api.onAuthStatusChanged((status) => {
        setAuthStatus(status);
      }),
      api.onSyncProgress((payload) => {
        setProgress(payload);
        if (!payload.running && (payload.phase === 'done' || payload.phase === 'cancelled')) {
          refreshFiles();
          refreshCachedCourses();
          if (payload.message) notify(payload.message);
        }
      }),
      api.onSyncLog((entry) => {
        setLogs((prev) => {
          const next = [...prev, entry];
          return next.length > 600 ? next.slice(next.length - 600) : next;
        });
      })
    ];

    return () => {
      mounted = false;
      unlistenPromises.forEach((p) => p.then((fn) => fn()));
    };
  }, [notify, refreshFiles, refreshCachedCourses]);

  // Listen to OS color scheme changes when theme === 'system'
  useEffect(() => {
    const theme = bootstrap?.config.theme ?? 'system';
    applyThemeToDom(theme);
    if (theme !== 'system') return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const handler = () => applyThemeToDom('system');
    mq.addEventListener('change', handler);
    return () => mq.removeEventListener('change', handler);
  }, [bootstrap?.config.theme]);

  const toggleSidebar = useCallback(() => {
    const next = !sidebarCollapsed;
    setSidebarCollapsed(next);
    if (!bootstrap) return;
    const nextConfig: AppConfig = { ...bootstrap.config, sidebarCollapsed: next };
    setBootstrap({ ...bootstrap, config: nextConfig });
    api
      .saveConfig(nextConfig)
      .then((updated) => setBootstrap(updated))
      .catch(() => {});
  }, [sidebarCollapsed, bootstrap]);

  // Keyboard shortcut: Ctrl+B or Ctrl+\ toggles collapsible macOS sidebar
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && (e.key.toLowerCase() === 'b' || e.key === '\\')) {
        const tag = (e.target as HTMLElement | null)?.tagName;
        if (tag === 'INPUT' || tag === 'TEXTAREA') return;
        e.preventDefault();
        toggleSidebar();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [toggleSidebar]);

  // Load selected transcript document in ReaderView
  useEffect(() => {
    if (!activeFilePath) {
      setActiveDoc(null);
      return;
    }
    let cancelled = false;
    setLoadingDoc(true);
    api
      .readTranscript(activeFilePath)
      .then((doc) => {
        if (!cancelled) setActiveDoc(doc);
      })
      .catch((err) => {
        if (!cancelled) {
          setActiveDoc(null);
          notify(`读取文件失败：${String(err)}`);
        }
      })
      .finally(() => {
        if (!cancelled) setLoadingDoc(false);
      });
    return () => {
      cancelled = true;
    };
  }, [activeFilePath, notify]);

  const handleSaveConfig = async (nextConfig: AppConfig) => {
    try {
      const updated = await api.saveConfig(nextConfig);
      setBootstrap(updated);
      setStartDate(updated.config.startDate);
      setEndDate(updated.config.endDate || updated.today);
      applyThemeToDom(updated.config.theme);
      notify('设置已保存');
      refreshFiles();
    } catch (err) {
      notify(`保存失败：${String(err)}`);
    }
  };

  const handlePersistDates = async (nextStart: string, nextEnd: string) => {
    if (!bootstrap || !nextStart) return;
    if (nextStart === bootstrap.config.startDate && (nextEnd || null) === (bootstrap.config.endDate || null)) {
      return;
    }
    try {
      const updated = await api.saveConfig({
        ...bootstrap.config,
        startDate: nextStart,
        endDate: nextEnd === bootstrap.today ? null : nextEnd
      });
      setBootstrap(updated);
    } catch {
      // keep user editing smoothly
    }
  };

  const handleCycleTheme = async () => {
    if (!bootstrap) return;
    const order: AppConfig['theme'][] = ['system', 'light', 'dark'];
    const nextTheme = order[(order.indexOf(bootstrap.config.theme) + 1) % order.length];
    await handleSaveConfig({ ...bootstrap.config, theme: nextTheme });
  };

  const handlePickOutputDir = async (): Promise<string | null> => {
    try {
      const picked = await api.pickDirectory(bootstrap?.storage.resolvedOutputDir);
      if (picked && bootstrap) {
        await handleSaveConfig({ ...bootstrap.config, outputDir: picked });
      }
      return picked;
    } catch (err) {
      notify(`选择目录失败：${String(err)}`);
      return null;
    }
  };

  const handleCheckAuth = async () => {
    setAuthBusy(true);
    setAuthStatus((prev) => ({ ...prev, state: 'checking', message: '正在验证登录态...' }));
    try {
      const status = await api.checkAuth(true);
      setAuthStatus(status);
      notify(status.loggedIn ? '登录态有效' : '当前未登录');
    } catch (err) {
      notify(`校验失败：${String(err)}`);
    } finally {
      setAuthBusy(false);
    }
  };

  const handleLogin = async (switchAccount: boolean) => {
    setAuthBusy(true);
    try {
      const status = await api.startLogin(switchAccount);
      setAuthStatus(status);
      notify(switchAccount ? '已切换账号并登录成功' : '百步梯学堂登录成功');
    } catch (err) {
      notify(String(err));
    } finally {
      setAuthBusy(false);
    }
  };

  const handleLogout = async () => {
    setAuthBusy(true);
    try {
      const status = await api.logout();
      setAuthStatus(status);
      setCourses([]);
      notify('已退出登录并清除会话');
    } catch (err) {
      notify(`退出失败：${String(err)}`);
    } finally {
      setAuthBusy(false);
    }
  };

  const handleStartSync = async () => {
    if (!startDate) {
      notify('请先选择起始日期');
      return;
    }
    try {
      setLogs([]);
      await api.startSync(startDate, endDate || null);
    } catch (err) {
      notify(String(err));
    }
  };

  const handleScanCourses = async (jumpToCourses = false) => {
    if (!startDate) {
      notify('请先选择起始日期');
      return;
    }
    try {
      if (jumpToCourses) setActiveTab('courses');
      const list = await api.scanCourses(startDate, endDate || null);
      setCourses(list);
      notify(`课表已更新，共 ${list.length} 节已结束课次`);
    } catch (err) {
      notify(String(err));
    }
  };

  const handleExportSelected = async (sessions: CourseSession[], forceOverwrite: boolean) => {
    try {
      await api.exportSelected(sessions, forceOverwrite);
      notify(`正在处理所选 ${sessions.length} 节课次...`);
    } catch (err) {
      notify(String(err));
    }
  };

  const handleCancel = async () => {
    try {
      await api.cancelTask();
      notify('正在取消当前任务...');
    } catch (err) {
      notify(String(err));
    }
  };

  const handleOpenInReader = (relativePath: string) => {
    setActiveFilePath(relativePath);
    setActiveTab('reader');
  };

  const handleExportFormatted = async (content: string, defaultName: string, ext: 'md' | 'txt') => {
    try {
      const target = await api.pickSaveFile(defaultName, ext);
      if (!target) return;
      await api.saveTextFile(target, content);
      notify(`已导出：${target.split(/[\\/]/).pop()}`);
    } catch (err) {
      notify(`导出失败：${String(err)}`);
    }
  };

  if (!bootstrap) {
    return (
      <div className="boot-screen">
        <span>正在启动 SCUT 课次转写台...</span>
      </div>
    );
  }

  return (
    <div className={`app-frame ${sidebarCollapsed ? 'sidebar-collapsed' : ''}`}>
      <Sidebar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        collapsed={sidebarCollapsed}
        onToggleCollapse={toggleSidebar}
        courseCount={courses.length}
        fileCount={files.length}
        authStatus={authStatus}
        authBusy={authBusy}
        onLogin={handleLogin}
        onCheckAuth={handleCheckAuth}
        onLogout={handleLogout}
        theme={bootstrap.config.theme}
        onCycleTheme={handleCycleTheme}
        storageMode={bootstrap.storage.mode}
        appVersion={bootstrap.appVersion}
        taskRunning={progress.running}
      />

      <main className="main-workspace">
        {activeTab === 'sync' && (
          <SyncView
            config={bootstrap.config}
            storage={bootstrap.storage}
            today={bootstrap.today}
            authStatus={authStatus}
            startDate={startDate}
            endDate={endDate}
            onStartDateChange={setStartDate}
            onEndDateChange={setEndDate}
            onPersistDates={handlePersistDates}
            progress={progress}
            logs={logs}
            onClearLogs={() => setLogs([])}
            onStartSync={handleStartSync}
            onScanOnly={() => handleScanCourses(true)}
            onCancel={handleCancel}
            onOpenOutputDir={() => api.revealInExplorer(null).catch((e) => notify(String(e)))}
            onPickOutputDir={handlePickOutputDir}
            onDismissFirstRun={() => handleSaveConfig(bootstrap.config)}
          />
        )}

        {activeTab === 'courses' && (
          <CoursesView
            courses={courses}
            startDate={startDate}
            endDate={endDate || bootstrap.today}
            taskRunning={progress.running}
            progress={progress}
            onScanCourses={() => handleScanCourses(false)}
            onCancel={handleCancel}
            onExportSelected={handleExportSelected}
            onOpenInReader={handleOpenInReader}
          />
        )}

        {activeTab === 'reader' && (
          <ReaderView
            files={files}
            activePath={activeFilePath}
            document={activeDoc}
            loadingDoc={loadingDoc}
            onSelectFile={setActiveFilePath}
            onRefreshFiles={refreshFiles}
            onRevealInExplorer={(rel) => api.revealInExplorer(rel).catch((e) => notify(String(e)))}
            onExportFormatted={handleExportFormatted}
            onNotify={notify}
          />
        )}

        {activeTab === 'settings' && (
          <SettingsView
            config={bootstrap.config}
            storage={bootstrap.storage}
            taskRunning={progress.running}
            onSaveConfig={handleSaveConfig}
            onPickOutputDir={handlePickOutputDir}
            onOpenOutputDir={() => api.revealInExplorer(null).catch((e) => notify(String(e)))}
            onOpenDataFolder={() => api.openDataFolder().catch((e) => notify(String(e)))}
          />
        )}
      </main>

      {toast && (
        <div className="toast" role="status" aria-live="polite">
          {toast}
        </div>
      )}
    </div>
  );
}
