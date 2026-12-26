// Runs before every page and frame on Linux: sites that offer their videos in several forms are told to take H.264, which
// nearly every computer decodes in its graphics chip. VP9 and AV1 would load the processor. Where H.264 isn't installed, or
// a site has nothing else, nothing changes.
(function () {
  var heavy = /(vp0?9|av01|vp8)/i, avc = 'video/mp4; codecs="avc1.640028"';
  [window.MediaSource, window.ManagedMediaSource, window.WebKitMediaSource].forEach(function (m) {
    if (!m || !m.isTypeSupported) return;
    var real = m.isTypeSupported.bind(m);
    if (!real(avc)) return;
    m.isTypeSupported = function (t) { return !heavy.test(String(t)) && real(t); };
  });
  var c = navigator.mediaCapabilities;
  if (c && c.decodingInfo && window.MediaSource && MediaSource.isTypeSupported(avc)) {
    var ask = c.decodingInfo.bind(c);
    c.decodingInfo = function (q) {
      return ask(q).then(function (a) {
        if (q && q.type === 'media-source' && q.video && heavy.test(q.video.contentType))
          return { supported: false, smooth: false, powerEfficient: false, configuration: q };
        return a;
      });
    };
  }
})();
