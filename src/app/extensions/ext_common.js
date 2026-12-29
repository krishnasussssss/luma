(function () {
  var g = typeof globalThis !== "undefined" ? globalThis : self;
  if (!g || g.__lumenExtBridgeInstalled) return;
  g.__lumenExtBridgeInstalled = true;

  var cfg = g.__LUMEN_BRIDGE_CFG__ || {};
  var ctxKind = cfg.ctxKind || "page";
  var extId = cfg.extId || "";
  var rpcFn = g.__LUMEN_EXT_RPC__;
  if (typeof rpcFn !== "function") return;

  var ch = g.chrome;
  if (!ch) {
    ch = {};
    try { g.chrome = ch; } catch (_) {}
  }
  if (!extId && ch.runtime && ch.runtime.id) {
    extId = ch.runtime.id;
  }

  var listeners = Object.create(null);
  function getListeners(name) {
    if (!listeners[name]) listeners[name] = [];
    return listeners[name];
  }
  function makeEvent(name, nativeEv) {
    return {
      addListener: function (fn) {
        if (typeof fn !== "function") return;
        var list = getListeners(name);
        if (list.indexOf(fn) === -1) list.push(fn);
        if (nativeEv && typeof nativeEv.addListener === "function") {
          try { nativeEv.addListener(fn); } catch (_) {}
        }
      },
      removeListener: function (fn) {
        var list = getListeners(name);
        var idx = list.indexOf(fn);
        if (idx !== -1) list.splice(idx, 1);
        if (nativeEv && typeof nativeEv.removeListener === "function") {
          try { nativeEv.removeListener(fn); } catch (_) {}
        }
      },
      hasListener: function (fn) {
        return getListeners(name).indexOf(fn) !== -1 ||
          Boolean(nativeEv && typeof nativeEv.hasListener === "function" && nativeEv.hasListener(fn));
      },
      hasListeners: function () {
        return getListeners(name).length > 0 ||
          Boolean(nativeEv && typeof nativeEv.hasListeners === "function" && nativeEv.hasListeners());
      }
    };
  }

  g.__lumenExtEmitEvent = function (name, args) {
    var list = listeners[name];
    if (!list || !list.length) return;
    var snap = list.slice();
    var arr = Array.isArray(args) ? args : (args === undefined ? [] : [args]);
    for (var i = 0; i < snap.length; i++) {
      try { snap[i].apply(null, arr); } catch (_) {}
    }
  };

  function setLastError(msg) {
    try {
      if (!ch.runtime) ch.runtime = {};
      if (msg) {
        ch.runtime.lastError = { message: String(msg) };
      } else {
        try { delete ch.runtime.lastError; } catch (_) { ch.runtime.lastError = undefined; }
      }
    } catch (_) {}
  }

  function apiCall(method, params, cb, xform) {
    var p = rpcFn(method, params || {}).then(function (res) {
      return xform ? xform(res) : res;
    });
    if (typeof cb === "function") {
      p.then(
        function (val) {
          setLastError(null);
          try { cb(val); } catch (_) {}
        },
        function (err) {
          setLastError(err && err.message ? err.message : String(err));
          try { cb(undefined); } catch (_) {}
        }
      );
      return undefined;
    }
    return p;
  }

  // Keep a mapping between native WebView2 tab IDs and Lumen TabIds.
  var nativeToLumen = new Map();
  var lumenToNative = new Map();
  var origTabs = ch.tabs || {};
  var origTabsQuery = typeof origTabs.query === "function" ? origTabs.query.bind(origTabs) : null;
  var origTabsSendMessage = typeof origTabs.sendMessage === "function" ? origTabs.sendMessage.bind(origTabs) : null;

  function normUrlKey(u) {
    if (!u || typeof u !== "string") return "";
    return u.replace(/#.*$/, "").replace(/\/+$/, "").toLowerCase();
  }

  function readNativeTabs() {
    if (!origTabsQuery) return Promise.resolve([]);
    return new Promise(function (resolve) {
      try {
        var ret = origTabsQuery({}, function (list) {
          resolve(Array.isArray(list) ? list : []);
        });
        if (ret && typeof ret.then === "function") {
          ret.then(function (list) {
            resolve(Array.isArray(list) ? list : []);
          }, function () { resolve([]); });
        }
      } catch (_) {
        resolve([]);
      }
    });
  }

  function mergeTabs(lumenTabs, nativeList) {
    var pool = (nativeList || []).filter(function (nt) {
      var u = (nt && (nt.url || nt.pendingUrl)) || "";
      return !u.startsWith("lumen://localhost/__ui/") && !u.startsWith("http://lumen.localhost/__ui/");
    });
    var used = Object.create(null);
    return (lumenTabs || []).map(function (lt) {
      var key = normUrlKey(lt.url);
      var matchIdx = -1;
      for (var i = 0; i < pool.length; i++) {
        if (used[i]) continue;
        if (normUrlKey(pool[i].url || pool[i].pendingUrl) === key) {
          if (lt.active && pool[i].active) { matchIdx = i; break; }
          if (matchIdx === -1) matchIdx = i;
        }
      }
      var finalId = lt.id;
      if (matchIdx !== -1) {
        used[matchIdx] = true;
        var nid = pool[matchIdx].id;
        if (typeof nid === "number" && nid > 0) {
          nativeToLumen.set(nid, lt.id);
          lumenToNative.set(lt.id, nid);
          finalId = nid;
        }
      } else if (lumenToNative.has(lt.id)) {
        finalId = lumenToNative.get(lt.id);
      }
      return {
        id: finalId,
        index: lt.index,
        windowId: lt.windowId || 1,
        active: Boolean(lt.active),
        highlighted: Boolean(lt.active),
        selected: Boolean(lt.active),
        pinned: Boolean(lt.pinned),
        incognito: Boolean(lt.incognito),
        url: lt.url || "",
        pendingUrl: lt.pendingUrl || undefined,
        title: lt.title || "",
        favIconUrl: lt.favIconUrl || undefined,
        status: lt.status || "complete",
        audible: Boolean(lt.audible),
        mutedInfo: { muted: Boolean(lt.muted) },
        groupId: typeof lt.groupId === "number" ? lt.groupId : -1,
        width: lt.width || 1280,
        height: lt.height || 800
      };
    });
  }

  function resolveNativeTabId(anyId) {
    if (lumenToNative.has(anyId)) return lumenToNative.get(anyId);
    return anyId;
  }

  function resolveLumenTabId(anyId) {
    if (nativeToLumen.has(anyId)) return nativeToLumen.get(anyId);
    return anyId;
  }

  function matchesUrlGlob(url, pat) {
    if (!pat || pat === "<all_urls>") return true;
    var rx = "^" + String(pat).replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".") + "$";
    try { return new RegExp(rx, "i").test(url || ""); } catch (_) { return false; }
  }

  function filterTabs(allTabs, info) {
    if (!info) return allTabs;
    return allTabs.filter(function (t) {
      if (typeof info.active === "boolean" && t.active !== info.active) return false;
      if (typeof info.pinned === "boolean" && t.pinned !== info.pinned) return false;
      if (typeof info.audible === "boolean" && t.audible !== info.audible) return false;
      if (typeof info.muted === "boolean" && Boolean(t.mutedInfo && t.mutedInfo.muted) !== info.muted) return false;
      if (typeof info.index === "number" && t.index !== info.index) return false;
      if (typeof info.groupId === "number" && t.groupId !== info.groupId) return false;
      if (typeof info.status === "string" && t.status !== info.status) return false;
      if (typeof info.windowId === "number") {
        var targetWin = info.windowId < 0 ? 1 : info.windowId;
        if (t.windowId !== targetWin) return false;
      }
      if ((info.currentWindow || info.lastFocusedWindow) && t.windowId !== 1) return false;
      if (info.url) {
        var pats = Array.isArray(info.url) ? info.url : [info.url];
        if (!pats.some(function (p) { return matchesUrlGlob(t.url, p); })) return false;
      }
      if (info.title && !matchesUrlGlob(t.title, info.title)) return false;
      return true;
    });
  }

  function setProp(obj, key, val) {
    try {
      obj[key] = val;
    } catch (_) {
      try {
        Object.defineProperty(obj, key, { value: val, configurable: true, writable: true, enumerable: true });
      } catch (_) {}
    }
  }

  // ---- chrome.tabs ----
  var tabsApi = {};
  for (var tk in origTabs) {
    if (Object.prototype.hasOwnProperty.call(origTabs, tk)) {
      tabsApi[tk] = origTabs[tk];
    }
  }
  tabsApi.TAB_ID_NONE = -1;
  tabsApi.query = function (queryInfo, cb) {
    var info = queryInfo;
    if (typeof queryInfo === "function") { cb = queryInfo; info = {}; }
    var p = Promise.all([rpcFn("tabs.list", {}), readNativeTabs()]).then(function (pair) {
      var merged = mergeTabs(pair[0] || [], pair[1] || []);
      return filterTabs(merged, info || {});
    });
    if (typeof cb === "function") {
      p.then(function (res) { setLastError(null); try { cb(res); } catch (_) {} },
             function (e) { setLastError(e && e.message ? e.message : String(e)); try { cb([]); } catch (_) {} });
      return undefined;
    }
    return p;
  };
  tabsApi.get = function (tabId, cb) {
    var lid = resolveLumenTabId(tabId);
    return apiCall("tabs.get", { tabId: lid }, cb, function (t) {
      if (!t) return null;
      return Object.assign({}, t, { id: resolveNativeTabId(t.id) });
    });
  };
  tabsApi.getCurrent = function (cb) {
    return tabsApi.query({ active: true, currentWindow: true }, typeof cb === "function" ? function (arr) {
      cb(arr && arr[0] ? arr[0] : undefined);
    } : undefined);
  };
  tabsApi.create = function (props, cb) {
    if (typeof props === "function") { cb = props; props = {}; }
    return apiCall("tabs.create", props || {}, cb);
  };
  tabsApi.update = function (tabId, props, cb) {
    if (typeof tabId === "object" && tabId !== null) { cb = props; props = tabId; tabId = undefined; }
    var params = Object.assign({}, props || {}, tabId !== undefined ? { tabId: resolveLumenTabId(tabId) } : {});
    return apiCall("tabs.update", params, cb);
  };
  tabsApi.remove = function (tabIds, cb) {
    var ids = (Array.isArray(tabIds) ? tabIds : [tabIds]).map(resolveLumenTabId);
    return apiCall("tabs.remove", { tabIds: ids }, cb);
  };
  tabsApi.reload = function (tabId, props, cb) {
    if (typeof tabId === "function") { cb = tabId; tabId = undefined; props = {}; }
    else if (typeof props === "function") { cb = props; props = {}; }
    return apiCall("tabs.reload", { tabId: tabId !== undefined ? resolveLumenTabId(tabId) : null }, cb);
  };
  tabsApi.duplicate = function (tabId, cb) {
    return apiCall("tabs.duplicate", { tabId: resolveLumenTabId(tabId) }, cb);
  };
  tabsApi.captureVisibleTab = function (windowId, options, cb) {
    if (typeof windowId === "function") { cb = windowId; windowId = undefined; options = {}; }
    else if (typeof windowId === "object" && windowId !== null) { cb = options; options = windowId; windowId = undefined; }
    else if (typeof options === "function") { cb = options; options = {}; }
    return apiCall("tabs.captureVisibleTab", {
      windowId: typeof windowId === "number" ? windowId : null,
      format: (options && options.format) || "png",
      quality: (options && options.quality) || 92
    }, cb);
  };
  if (origTabsSendMessage) {
    tabsApi.sendMessage = function (tabId, message, options, cb) {
      var nid = resolveNativeTabId(tabId);
      if (typeof options === "function") {
        return origTabsSendMessage(nid, message, options);
      }
      if (options !== undefined && cb !== undefined) {
        return origTabsSendMessage(nid, message, options, cb);
      }
      if (options !== undefined) {
        return origTabsSendMessage(nid, message, options);
      }
      return origTabsSendMessage(nid, message);
    };
  }
  tabsApi.onActivated = makeEvent("tabs.onActivated", origTabs.onActivated);
  tabsApi.onUpdated = makeEvent("tabs.onUpdated", origTabs.onUpdated);
  tabsApi.onCreated = makeEvent("tabs.onCreated", origTabs.onCreated);
  tabsApi.onRemoved = makeEvent("tabs.onRemoved", origTabs.onRemoved);
  setProp(ch, "tabs", tabsApi);

  // ---- chrome.windows ----
  var origWin = ch.windows || {};
  var winApi = {};
  for (var wk in origWin) {
    if (Object.prototype.hasOwnProperty.call(origWin, wk)) winApi[wk] = origWin[wk];
  }
  winApi.WINDOW_ID_NONE = -1;
  winApi.WINDOW_ID_CURRENT = -2;
  winApi.get = function (winId, getInfo, cb) {
    if (typeof getInfo === "function") { cb = getInfo; getInfo = {}; }
    return apiCall("windows.get", { windowId: winId, populate: Boolean(getInfo && getInfo.populate) }, cb);
  };
  winApi.getCurrent = function (getInfo, cb) {
    if (typeof getInfo === "function") { cb = getInfo; getInfo = {}; }
    return apiCall("windows.getCurrent", { populate: Boolean(getInfo && getInfo.populate) }, cb);
  };
  winApi.getLastFocused = function (getInfo, cb) {
    if (typeof getInfo === "function") { cb = getInfo; getInfo = {}; }
    return apiCall("windows.getLastFocused", { populate: Boolean(getInfo && getInfo.populate) }, cb);
  };
  winApi.getAll = function (getInfo, cb) {
    if (typeof getInfo === "function") { cb = getInfo; getInfo = {}; }
    return apiCall("windows.getAll", { populate: Boolean(getInfo && getInfo.populate) }, cb);
  };
  winApi.create = function (createData, cb) {
    if (typeof createData === "function") { cb = createData; createData = {}; }
    return apiCall("windows.create", createData || {}, cb);
  };
  winApi.update = function (winId, updateInfo, cb) {
    return apiCall("windows.update", Object.assign({}, updateInfo || {}, { windowId: winId }), cb);
  };
  winApi.remove = function (winId, cb) {
    return apiCall("windows.remove", { windowId: winId }, cb);
  };
  winApi.onCreated = makeEvent("windows.onCreated", origWin.onCreated);
  winApi.onRemoved = makeEvent("windows.onRemoved", origWin.onRemoved);
  winApi.onFocusChanged = makeEvent("windows.onFocusChanged", origWin.onFocusChanged);
  setProp(ch, "windows", winApi);

  // ---- chrome.action / browserAction / pageAction ----
  function buildActionProxy(orig) {
    var act = {};
    for (var ak in (orig || {})) {
      if (Object.prototype.hasOwnProperty.call(orig, ak)) act[ak] = orig[ak];
    }
    act.setBadgeText = function (details, cb) {
      return apiCall("action.setBadgeText", { extId: extId, text: String((details && details.text) || "") }, cb);
    };
    act.getBadgeText = function (details, cb) {
      if (typeof details === "function") { cb = details; details = {}; }
      return apiCall("action.getBadgeText", { extId: extId }, cb);
    };
    act.setBadgeBackgroundColor = function (details, cb) {
      return apiCall("action.setBadgeBackgroundColor", { extId: extId, color: details && details.color }, cb);
    };
    act.getBadgeBackgroundColor = function (details, cb) {
      if (typeof details === "function") { cb = details; details = {}; }
      return apiCall("action.getBadgeBackgroundColor", { extId: extId }, cb);
    };
    act.setBadgeTextColor = function (details, cb) {
      return apiCall("action.setBadgeTextColor", { extId: extId, color: details && details.color }, cb);
    };
    act.setTitle = function (details, cb) {
      return apiCall("action.setTitle", { extId: extId, title: String((details && details.title) || "") }, cb);
    };
    act.getTitle = function (details, cb) {
      if (typeof details === "function") { cb = details; details = {}; }
      return apiCall("action.getTitle", { extId: extId }, cb);
    };
    act.setPopup = function (details, cb) {
      return apiCall("action.setPopup", { extId: extId, popup: String((details && details.popup) || "") }, cb);
    };
    act.getPopup = function (details, cb) {
      if (typeof details === "function") { cb = details; details = {}; }
      return apiCall("action.getPopup", { extId: extId }, cb);
    };
    act.setIcon = function (details, cb) {
      var path = details && details.path;
      var iconPath = typeof path === "string" ? path : (path && (path["32"] || path["48"] || path["16"] || Object.values(path)[0])) || null;
      return apiCall("action.setIcon", { extId: extId, path: iconPath }, cb);
    };
    act.enable = function (tabId, cb) {
      if (typeof tabId === "function") { cb = tabId; }
      return apiCall("action.setEnabled", { extId: extId, enabled: true }, cb);
    };
    act.disable = function (tabId, cb) {
      if (typeof tabId === "function") { cb = tabId; }
      return apiCall("action.setEnabled", { extId: extId, enabled: false }, cb);
    };
    act.openPopup = function (options, cb) {
      if (typeof options === "function") { cb = options; }
      return apiCall("action.openPopup", { extId: extId }, cb);
    };
    act.onClicked = makeEvent("action.onClicked", orig && orig.onClicked);
    return act;
  }
  setProp(ch, "action", buildActionProxy(ch.action));
  setProp(ch, "browserAction", buildActionProxy(ch.browserAction || ch.action));
  setProp(ch, "pageAction", buildActionProxy(ch.pageAction || ch.action));

  // ---- chrome.sidePanel ----
  var origSide = ch.sidePanel || {};
  var sideApi = {};
  for (var sk in origSide) {
    if (Object.prototype.hasOwnProperty.call(origSide, sk)) sideApi[sk] = origSide[sk];
  }
  sideApi.setOptions = function (opts, cb) {
    return apiCall("sidePanel.setOptions", Object.assign({ extId: extId }, opts || {}), cb);
  };
  sideApi.getOptions = function (opts, cb) {
    if (typeof opts === "function") { cb = opts; opts = {}; }
    return apiCall("sidePanel.getOptions", Object.assign({ extId: extId }, opts || {}), cb);
  };
  sideApi.open = function (opts, cb) {
    return apiCall("sidePanel.open", Object.assign({ extId: extId }, opts || {}), cb);
  };
  sideApi.setPanelBehavior = function (behavior, cb) {
    return apiCall("sidePanel.setPanelBehavior", Object.assign({ extId: extId }, behavior || {}), cb);
  };
  sideApi.getPanelBehavior = function (cb) {
    return apiCall("sidePanel.getPanelBehavior", { extId: extId }, cb);
  };
  setProp(ch, "sidePanel", sideApi);

  // ---- chrome.runtime ----
  if (ch.runtime) {
    var rt = ch.runtime;
    rt.openOptionsPage = function (cb) {
      return apiCall("runtime.openOptionsPage", { extId: extId }, cb);
    };
    rt.setUninstallURL = function (url, cb) {
      return apiCall("runtime.setUninstallURL", { extId: extId, url: url || "" }, cb);
    };
    if (ctxKind === "side_panel") {
      var origGetContexts = typeof rt.getContexts === "function" ? rt.getContexts.bind(rt) : null;
      rt.getContexts = function (filter, cb) {
        if (typeof filter === "function") { cb = filter; filter = {}; }
        var p = (origGetContexts ? origGetContexts(filter || {}) : Promise.resolve([]))
          .catch(function () { return []; })
          .then(function (list) {
            var arr = Array.isArray(list) ? list.slice() : [];
            var wantTypes = filter && Array.isArray(filter.contextTypes) ? filter.contextTypes : null;
            if (!wantTypes || wantTypes.indexOf("SIDE_PANEL") !== -1) {
              var hasSp = arr.some(function (c) { return c && c.contextType === "SIDE_PANEL"; });
              if (!hasSp) {
                arr.push({
                  contextType: "SIDE_PANEL",
                  contextId: "lumen-side-panel",
                  documentId: "lumen-side-panel",
                  documentOrigin: location ? location.origin : "",
                  documentUrl: location ? location.href : "",
                  incognito: false,
                  tabId: -1,
                  windowId: 1
                });
              }
            }
            return arr;
          });
        if (typeof cb === "function") { p.then(cb); return undefined; }
        return p;
      };
    }
  }

  // ---- chrome.scripting & MV2 tabs.executeScript / insertCSS fallback ----
  var origScripting = ch.scripting || {};
  var scriptingApi = {};
  for (var scp in origScripting) {
    if (Object.prototype.hasOwnProperty.call(origScripting, scp)) scriptingApi[scp] = origScripting[scp];
  }
  function toCallableSource(injection) {
    if (injection && typeof injection.func === "function") {
      var argsJson = JSON.stringify(Array.isArray(injection.args) ? injection.args : []);
      return "(" + injection.func.toString() + ").apply(null, " + argsJson + ")";
    }
    return null;
  }
  scriptingApi.executeScript = function (injection, cb) {
    var inj = Object.assign({}, injection || {});
    if (inj.target && typeof inj.target.tabId === "number") {
      inj.target = Object.assign({}, inj.target, { tabId: resolveNativeTabId(inj.target.tabId) });
    }
    var nativeTry = typeof origScripting.executeScript === "function"
      ? origScripting.executeScript(inj)
      : Promise.reject(new Error("native scripting unavailable"));
    var p = Promise.resolve(nativeTry).catch(function (nativeErr) {
      return rpcFn("scripting.executeScript", {
        extId: extId,
        tabId: inj.target ? resolveLumenTabId(inj.target.tabId) : null,
        files: Array.isArray(inj.files) ? inj.files : null,
        code: toCallableSource(inj),
        world: inj.world || "ISOLATED"
      }).catch(function () {
        throw nativeErr;
      });
    });
    if (typeof cb === "function") {
      p.then(function (res) { setLastError(null); try { cb(res); } catch (_) {} },
             function (e) { setLastError(e && e.message ? e.message : String(e)); try { cb(undefined); } catch (_) {} });
      return undefined;
    }
    return p;
  };
  scriptingApi.insertCSS = function (injection, cb) {
    var inj = Object.assign({}, injection || {});
    if (inj.target && typeof inj.target.tabId === "number") {
      inj.target = Object.assign({}, inj.target, { tabId: resolveNativeTabId(inj.target.tabId) });
    }
    var nativeTry = typeof origScripting.insertCSS === "function"
      ? origScripting.insertCSS(inj)
      : Promise.reject(new Error("native insertCSS unavailable"));
    var p = Promise.resolve(nativeTry).catch(function (nativeErr) {
      return rpcFn("scripting.insertCSS", {
        extId: extId,
        tabId: inj.target ? resolveLumenTabId(inj.target.tabId) : null,
        files: Array.isArray(inj.files) ? inj.files : null,
        css: typeof inj.css === "string" ? inj.css : null
      }).catch(function () {
        throw nativeErr;
      });
    });
    if (typeof cb === "function") {
      p.then(function () { setLastError(null); try { cb(); } catch (_) {} },
             function (e) { setLastError(e && e.message ? e.message : String(e)); try { cb(); } catch (_) {} });
      return undefined;
    }
    return p;
  };
  scriptingApi.removeCSS = function (injection, cb) {
    var inj = Object.assign({}, injection || {});
    if (inj.target && typeof inj.target.tabId === "number") {
      inj.target = Object.assign({}, inj.target, { tabId: resolveNativeTabId(inj.target.tabId) });
    }
    var nativeTry = typeof origScripting.removeCSS === "function"
      ? origScripting.removeCSS(inj)
      : Promise.reject(new Error("native removeCSS unavailable"));
    var p = Promise.resolve(nativeTry).catch(function () {
      return rpcFn("scripting.removeCSS", {
        extId: extId,
        tabId: inj.target ? resolveLumenTabId(inj.target.tabId) : null,
        files: Array.isArray(inj.files) ? inj.files : null,
        css: typeof inj.css === "string" ? inj.css : null
      });
    });
    if (typeof cb === "function") {
      p.then(function () { setLastError(null); try { cb(); } catch (_) {} },
             function () { try { cb(); } catch (_) {} });
      return undefined;
    }
    return p;
  };
  setProp(ch, "scripting", scriptingApi);

  // Legacy MV2 chrome.tabs.executeScript / insertCSS compatibility
  tabsApi.executeScript = function (tabId, details, cb) {
    if (typeof tabId === "object" && tabId !== null) { cb = details; details = tabId; tabId = undefined; }
    var d = details || {};
    var target = tabId !== undefined ? { tabId: tabId } : null;
    if (!target) {
      return tabsApi.getCurrent().then(function (t) {
        return rpcFn("scripting.executeScript", {
          extId: extId,
          tabId: t ? resolveLumenTabId(t.id) : null,
          files: d.file ? [d.file] : null,
          code: typeof d.code === "string" ? d.code : null
        });
      });
    }
    return apiCall("scripting.executeScript", {
      extId: extId,
      tabId: resolveLumenTabId(target.tabId),
      files: d.file ? [d.file] : null,
      code: typeof d.code === "string" ? d.code : null
    }, cb);
  };
  tabsApi.insertCSS = function (tabId, details, cb) {
    if (typeof tabId === "object" && tabId !== null) { cb = details; details = tabId; tabId = undefined; }
    var d = details || {};
    return apiCall("scripting.insertCSS", {
      extId: extId,
      tabId: tabId !== undefined ? resolveLumenTabId(tabId) : null,
      files: d.file ? [d.file] : null,
      css: typeof d.code === "string" ? d.code : null
    }, cb);
  };

  // ---- chrome.commands ----
  var origCmd = ch.commands || {};
  var cmdApi = {};
  for (var ck in origCmd) {
    if (Object.prototype.hasOwnProperty.call(origCmd, ck)) cmdApi[ck] = origCmd[ck];
  }
  cmdApi.getAll = function (cb) {
    return apiCall("commands.getAll", { extId: extId }, cb);
  };
  cmdApi.onCommand = makeEvent("commands.onCommand", origCmd.onCommand);
  setProp(ch, "commands", cmdApi);

  // ---- Legacy MV2 chrome.extension compatibility ----
  var origExt = ch.extension || {};
  var extApi = {};
  for (var ek in origExt) {
    if (Object.prototype.hasOwnProperty.call(origExt, ek)) extApi[ek] = origExt[ek];
  }
  if (typeof extApi.getURL !== "function" && ch.runtime && typeof ch.runtime.getURL === "function") {
    extApi.getURL = function (path) { return ch.runtime.getURL(path); };
  }
  if (typeof extApi.getViews !== "function") {
    extApi.getViews = function () { return []; };
  }
  if (typeof extApi.getBackgroundPage !== "function") {
    extApi.getBackgroundPage = function () { return null; };
  }
  if (typeof extApi.isAllowedIncognitoAccess !== "function") {
    extApi.isAllowedIncognitoAccess = function (cb) {
      if (typeof cb === "function") { cb(false); return undefined; }
      return Promise.resolve(false);
    };
  }
  if (typeof extApi.isAllowedFileSchemeAccess !== "function") {
    extApi.isAllowedFileSchemeAccess = function (cb) {
      if (typeof cb === "function") { cb(false); return undefined; }
      return Promise.resolve(false);
    };
  }
  if (typeof extApi.sendRequest !== "function" && ch.runtime && typeof ch.runtime.sendMessage === "function") {
    extApi.sendRequest = function (extOrMsg, msg, cb) {
      if (typeof extOrMsg === "string") return ch.runtime.sendMessage(extOrMsg, msg, cb);
      return ch.runtime.sendMessage(extOrMsg, msg);
    };
  }
  if (!extApi.onRequest && ch.runtime && ch.runtime.onMessage) {
    extApi.onRequest = ch.runtime.onMessage;
  }
  try {
    Object.defineProperty(extApi, "lastError", {
      configurable: true,
      get: function () { return ch.runtime ? ch.runtime.lastError : undefined; }
    });
  } catch (_) {}
  setProp(ch, "extension", extApi);

  // ---- chrome.identity (OAuth2 WebAuthFlow + token cache) ----
  var origId = ch.identity || {};
  var idApi = {};
  for (var ik in origId) {
    if (Object.prototype.hasOwnProperty.call(origId, ik)) idApi[ik] = origId[ik];
  }
  idApi.getRedirectURL = function (path) {
    var clean = String(path || "").replace(/^\/+/, "");
    return "https://" + String(extId || "").toLowerCase() + ".chromiumapp.org/" + clean;
  };
  idApi.launchWebAuthFlow = function (details, cb) {
    return apiCall("identity.launchWebAuthFlow", Object.assign({ extId: extId }, details || {}), cb);
  };
  idApi.getAuthToken = function (details, cb) {
    if (typeof details === "function") { cb = details; details = {}; }
    var p = rpcFn("identity.getAuthToken", Object.assign({ extId: extId }, details || {}));
    if (typeof cb === "function") {
      p.then(
        function (res) {
          setLastError(null);
          var tok = res && typeof res === "object" ? res.token : res;
          var scopes = res && typeof res === "object" ? res.grantedScopes : undefined;
          try { cb(tok, scopes); } catch (_) {}
        },
        function (err) {
          setLastError(err && err.message ? err.message : String(err));
          try { cb(undefined, undefined); } catch (_) {}
        }
      );
      return undefined;
    }
    return p;
  };
  idApi.removeCachedAuthToken = function (details, cb) {
    return apiCall("identity.removeCachedAuthToken", Object.assign({ extId: extId }, details || {}), cb);
  };
  idApi.clearAllCachedAuthTokens = function (cb) {
    return apiCall("identity.clearAllCachedAuthTokens", { extId: extId }, cb);
  };
  idApi.getProfileUserInfo = function (details, cb) {
    if (typeof details === "function") { cb = details; details = {}; }
    return apiCall("identity.getProfileUserInfo", Object.assign({ extId: extId }, details || {}), cb);
  };
  idApi.getAccounts = function (cb) {
    return apiCall("identity.getAccounts", { extId: extId }, cb);
  };
  idApi.onSignInChanged = makeEvent("identity.onSignInChanged", origId.onSignInChanged);
  setProp(ch, "identity", idApi);

  // ---- chrome.castSender API surface (non-Chrome runtime reports unavailable honestly) ----
  if (!ch.cast) {
    var castError = function (code, description, details) {
      this.code = code || "cancel";
      this.description = description || "";
      this.details = details || null;
    };
    var castUnavailErr = function () {
      return new castError(
        "cancel",
        "Google Cast receiver discovery is not available in Lumen (non-Chrome runtime)."
      );
    };
    var castApi = {
      isAvailable: false,
      VERSION: [1, 2],
      AutoJoinPolicy: {
        CUSTOM_CONTROLLER_SCOPED: "custom_controller_scoped",
        TAB_AND_ORIGIN_SCOPED: "tab_and_origin_scoped",
        ORIGIN_SCOPED: "origin_scoped",
        PAGE_SCOPED: "page_scoped"
      },
      DefaultActionPolicy: {
        CREATE_SESSION: "create_session",
        CAST_THIS_TAB: "cast_this_tab"
      },
      Capability: {
        VIDEO_OUT: "video_out",
        AUDIO_OUT: "audio_out",
        VIDEO_IN: "video_in",
        AUDIO_IN: "audio_in",
        MULTIZONE_GROUP: "multizone_group"
      },
      ErrorCode: {
        CANCEL: "cancel",
        TIMEOUT: "timeout",
        API_NOT_INITIALIZED: "api_not_initialized",
        INVALID_PARAMETER: "invalid_parameter",
        EXTENSION_NOT_COMPATIBLE: "extension_not_compatible",
        EXTENSION_MISSING: "extension_missing",
        RECEIVER_UNAVAILABLE: "receiver_unavailable",
        SESSION_ERROR: "session_error",
        CHANNEL_ERROR: "channel_error",
        LOAD_MEDIA_FAILED: "load_media_failed"
      },
      ReceiverAvailability: {
        AVAILABLE: "available",
        UNAVAILABLE: "unavailable"
      },
      ReceiverAction: { CAST: "cast", STOP: "stop" },
      ReceiverType: { CAST: "cast", DIAL: "dial", HANGOUT: "hangout", CUSTOM: "custom" },
      SenderPlatform: { CHROME: "chrome", IOS: "ios", ANDROID: "android" },
      SessionStatus: {
        CONNECTED: "connected",
        DISCONNECTED: "disconnected",
        STOPPED: "stopped"
      },
      media: {
        PlayerState: { IDLE: "IDLE", PLAYING: "PLAYING", PAUSED: "PAUSED", BUFFERING: "BUFFERING" },
        IdleReason: { CANCELLED: "CANCELLED", INTERRUPTED: "INTERRUPTED", FINISHED: "FINISHED", ERROR: "ERROR" },
        StreamType: { BUFFERED: "BUFFERED", LIVE: "LIVE", OTHER: "OTHER" },
        MediaCommand: { PAUSE: "pause", SEEK: "seek", STREAM_VOLUME: "stream_volume", STREAM_MUTE: "stream_mute" },
        DEFAULT_MEDIA_RECEIVER_APP_ID: "CC1AD845",
        MediaInfo: function (contentId, contentType) {
          this.contentId = contentId;
          this.contentType = contentType;
          this.streamType = "BUFFERED";
        },
        LoadRequest: function (mediaInfo) {
          this.media = mediaInfo;
          this.autoplay = true;
        },
        GenericMediaMetadata: function () { this.metadataType = 0; },
        MovieMediaMetadata: function () { this.metadataType = 1; },
        TvShowMediaMetadata: function () { this.metadataType = 2; },
        MusicTrackMediaMetadata: function () { this.metadataType = 3; },
        PhotoMediaMetadata: function () { this.metadataType = 4; },
        VolumeRequest: function (volume) { this.volume = volume; }
      },
      Error: castError,
      Image: function (url) { this.url = url; },
      Volume: function (level, muted) { this.level = level; this.muted = muted; },
      SessionRequest: function (appId, capabilities, timeout) {
        this.appId = appId;
        this.capabilities = capabilities || ["video_out", "audio_out"];
        this.requestSessionTimeout = timeout || 60000;
      },
      ApiConfig: function (sessionRequest, sessionListener, receiverListener, autoJoinPolicy, defaultActionPolicy) {
        this.sessionRequest = sessionRequest;
        this.sessionListener = sessionListener;
        this.receiverListener = receiverListener;
        this.autoJoinPolicy = autoJoinPolicy || "tab_and_origin_scoped";
        this.defaultActionPolicy = defaultActionPolicy || "create_session";
      },
      Receiver: function (label, friendlyName, capabilities, volume) {
        this.label = label;
        this.friendlyName = friendlyName;
        this.capabilities = capabilities || [];
        this.volume = volume || null;
      },
      initialize: function (apiConfig, successCb) {
        if (typeof successCb === "function") {
          try { successCb(); } catch (_) {}
        }
        if (apiConfig && typeof apiConfig.receiverListener === "function") {
          try { apiConfig.receiverListener("unavailable"); } catch (_) {}
        }
      },
      requestSession: function (_successCb, errorCb) {
        if (typeof errorCb === "function") {
          try { errorCb(castUnavailErr()); } catch (_) {}
        }
      },
      requestSessionById: function () {},
      addReceiverActionListener: function () {},
      removeReceiverActionListener: function () {},
      setCustomReceivers: function (_receivers, successCb) {
        if (typeof successCb === "function") try { successCb(); } catch (_) {}
      },
      setReceiverDisplayStatus: function (_receiver, successCb) {
        if (typeof successCb === "function") try { successCb(); } catch (_) {}
      },
      logMessage: function () {},
      unescape: function (str) { return String(str || ""); }
    };
    setProp(ch, "cast", castApi);
  }

  // ---- Cross-browser `browser.*` WebExtension Promise alias ----
  if (typeof g.browser === "undefined") {
    var wrapNs = function (src) {
      if (!src || typeof src !== "object") return src;
      return new Proxy(src, {
        get: function (target, prop) {
          var val = target[prop];
          if (typeof val === "function") {
            return function () {
              var args = Array.prototype.slice.call(arguments);
              if (args.length > 0 && typeof args[args.length - 1] === "function") {
                return val.apply(target, args);
              }
              try {
                var maybePromise = val.apply(target, args);
                if (maybePromise && typeof maybePromise.then === "function") {
                  return maybePromise;
                }
              } catch (_) {}
              return new Promise(function (resolve, reject) {
                args.push(function (res) {
                  var err = ch.runtime && ch.runtime.lastError;
                  if (err) reject(new Error(err.message || String(err)));
                  else resolve(res);
                });
                try { val.apply(target, args); } catch (e) { reject(e); }
              });
            };
          }
          if (val && typeof val === "object" && !Array.isArray(val)) {
            return wrapNs(val);
          }
          return val;
        }
      });
    };
    try { g.browser = wrapNs(ch); } catch (_) {}
  }
})();
