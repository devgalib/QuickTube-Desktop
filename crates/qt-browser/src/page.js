// Runs in every page and frame: tells the browser window which videos there are. It changes nothing on the page.
(function () {
  if (window.__qt) return;
  var post = window.ipc && window.ipc.postMessage;
  if (!post) return;
  var seen = new Set(), chosen = new WeakSet(), id = Math.random().toString(36).slice(2), touched = 0, last = '', round = 0;
  var files = [], known = new Set(), top = window === window.top, timer = 0;
  Object.defineProperty(window, '__qt', { value: 1 });
  // Playlists and media files the page asks for.
  var MEDIA = /\.(mp4|m4v|m4a|mp3|webm|mov|flv|m3u8|mpd)([?#]|$)|mime_type=video_mp4/i;
  function file(u) {
    if (!/^https?:/.test(u) || !MEDIA.test(u) || known.has(u) || /googlevideo\.com/.test(u)) return;
    known.add(u); files.push(u); soon();
  }
  try {
    new PerformanceObserver(function (l) { l.getEntries().forEach(function (e) { file(e.name); }); })
      .observe({ type: 'resource', buffered: true });
  } catch (x) {}
  // A press on a video, or on the controls over it, means the user picked that one.
  ['pointerdown', 'keydown'].forEach(function (n) {
    document.addEventListener(n, function (e) {
      if (!e.isTrusted) return;
      touched = Date.now();
      if (e.clientX == null) return;
      seen.forEach(function (v) {
        var r = v.getBoundingClientRect();
        if (e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) chosen.add(v);
      });
    }, true);
  });
  function mark(v) {
    if (!v || v.tagName !== 'VIDEO') return;
    seen.add(v);
    if (Date.now() - touched < 5000) chosen.add(v);
    soon();
  }
  document.addEventListener('play', function (e) { mark(e.target); }, true);
  ['playing', 'loadedmetadata'].forEach(function (n) { document.addEventListener(n, soon, true); });
  // Players inside a shadow tree send no events to the document.
  try {
    var play = HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play = function () { mark(this); return play.apply(this, arguments); };
  } catch (x) {}
  function walk(root, all) {
    root.querySelectorAll('video').forEach(function (v) { all.add(v); });
    root.querySelectorAll('*').forEach(function (e) { if (e.shadowRoot) walk(e.shadowRoot, all); });
  }
  // The video's own page: feeds and profiles show many videos under one address.
  var POST = ['/video/', '/photo/', '/reel/', '/reels/', '/p/', '/status/'].map(function (p) { return 'a[href*="' + p + '"]'; }).join();
  function own(v) {
    for (var i = 0, e = v; i < 12 && e; i++, e = e.parentElement) {
      if (e.matches(POST)) return e.href;
      var h = {}, l = e.querySelectorAll(POST);
      l.forEach(function (a) { h[a.href.split('?')[0]] = 1; });
      var n = Object.keys(h).length;
      if (n === 1) return l[0].href;
      if (n > 1) return '';
    }
    return '';
  }
  function meta(p) {
    var m = document.querySelector('meta[property="' + p + '"],meta[name="' + p + '"]');
    return m ? m.content : '';
  }
  function look() {
    timer = 0;
    try {
      var all = new Set(document.querySelectorAll('video')), w = window.innerWidth || 0;
      // Looking into every element is slow on long pages.
      if (round++ % 6 === 0) walk(document, all);
      seen.forEach(function (v) { if (v.isConnected) all.add(v); else seen.delete(v); });
      var videos = [];
      all.forEach(function (v) {
        seen.add(v);
        var s = new Set([v.currentSrc, v.src]);
        v.querySelectorAll('source').forEach(function (x) { s.add(x.src); });
        s.delete('');
        videos.push({
          sources: Array.from(s).slice(0, 8), chosen: chosen.has(v), playing: !v.paused && !v.ended,
          at: Math.min(1, Math.floor(v.currentTime * 2) / 2 || 0), seconds: isFinite(v.duration) ? v.duration : -1,
          muted: !!v.muted, loops: !!v.loop, width: v.getBoundingClientRect().width || 0, view: w,
          poster: v.poster || '', link: own(v)
        });
      });
      var fresh = files.splice(0, 40);
      var r = { frame: id, top: top, videos: videos.slice(0, 60), files: [] };
      if (top) { r.address = location.href; r.title = meta('og:title') || document.title; r.image = meta('og:image'); }
      var text = JSON.stringify(r);
      if (text === last && !fresh.length) return;
      if (!top && !videos.length && !fresh.length && !last) return;
      last = text;
      r.files = fresh;
      post(JSON.stringify(r));
    } catch (x) {}
  }
  function soon() { if (!timer) timer = setTimeout(look, 250); }
  setInterval(function () { if (!document.hidden) soon(); }, 2000);
  soon();
})();
