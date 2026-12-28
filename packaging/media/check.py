#!/usr/bin/env python3
"""check.py MEDIA FULL [PLAY]: does every kind of work the app gives ffmpeg, with the ffmpeg in the folder MEDIA, on files
made by FULL, a complete ffmpeg with x264, VP9, AV1 encoders and ffprobe beside it. PLAY is packaging/media/play.c,
compiled: it plays every kind of video through the player library in MEDIA. The arguments are the app's own (finish.rs,
pictures.rs, playback.rs, video.rs)."""
import base64, contextlib, http.server, json, os, pathlib, re, subprocess, sys, tempfile, threading

exe = ".exe" if os.name == "nt" else ""
paths = [pathlib.Path(p).resolve() for p in sys.argv[1:] if not p.startswith("--")]
media, full, player = paths[0], paths[1], paths[2] if len(paths) > 2 else None
mine, big = str(media / f"ffmpeg{exe}"), str(full if full.is_file() else full / f"ffmpeg{exe}")
probe = str(pathlib.Path(big).with_name(f"ffprobe{exe}"))
tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
os.chdir(tmp.name)
count, failed = 0, []


def run(program, *args, quiet=True):
    r = subprocess.run([program, "-hide_banner", "-nostdin", "-y", "-loglevel", "error", *args], capture_output=True, stdin=subprocess.DEVNULL)
    text = r.stderr.decode(errors="replace").strip()
    if r.returncode or quiet and text:
        raise AssertionError(f"exit {r.returncode}: {text[-600:]}")
    return r.stdout


def facts(file):
    r = subprocess.run([probe, "-v", "error", "-show_streams", "-show_format", "-of", "json", file], capture_output=True, stdin=subprocess.DEVNULL)
    d = json.loads(r.stdout)
    if r.returncode or r.stderr:
        raise AssertionError(r.stderr.decode(errors="replace"))
    run(big, "-xerror", "-i", file, "-map", "0:v?", "-map", "0:a?", "-f", "null", "-", quiet=False)
    return " ".join(s["codec_name"] for s in d["streams"]), float(d["format"].get("duration", 0)), d


def job(name, want, seconds, *args, out):
    """One run of our ffmpeg; the full one's ffprobe says what came out."""
    global count
    count += 1
    try:
        run(mine, *args, out)
        codecs, length, d = facts(out)
        assert codecs == want, f"{codecs} instead of {want}"
        assert seconds is None or abs(length - seconds) < 0.6, f"{length} s instead of {seconds}"
        print(f"ok    {name}: {codecs}, {length:.2f} s", flush=True)
        return d
    except (AssertionError, OSError, ValueError) as e:
        failed.append(name)
        print(f"FAIL  {name}: {e}", flush=True)


def ok(name, good, more=""):
    global count
    count += 1
    if not good:
        failed.append(name)
    print(f"{'ok   ' if good else 'FAIL '} {name}{': ' + str(more) if more else ''}", flush=True)


# ---- Files as sites send them
picture, tone = ["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=6"], ["-f", "lavfi", "-i", "sine=f=440:d=6:r=48000"]
encoders = run(big, "-encoders").decode()
av1 = ["libsvtav1", "-preset", "10"] if " libsvtav1 " in encoders else ["libaom-av1", "-cpu-used", "8"]
os.environ["SVT_LOG"] = "0"
for file, how in {
    "h264.mp4": [*picture, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "25"],
    "hevc.mp4": [*picture, "-c:v", "libx265", "-x265-params", "log-level=none", "-pix_fmt", "yuv420p", "-tag:v", "hvc1"],
    "vp9.webm": [*picture, "-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-pix_fmt", "yuv420p"],
    "vp8.webm": [*picture, "-c:v", "libvpx", "-deadline", "realtime", "-pix_fmt", "yuv420p"],
    "av1.mp4": [*picture, "-c:v", *av1, "-pix_fmt", "yuv420p"],
    "av1ten.mkv": [*picture, "-c:v", *av1, "-pix_fmt", "yuv420p10le"],
    "mpeg4.avi": [*picture, *tone, "-c:v", "mpeg4", "-c:a", "libmp3lame"],
    "flash.flv": [*picture, *tone, "-c:v", "flv", "-c:a", "libmp3lame", "-ar", "44100"],
    "aac.m4a": [*tone, "-c:a", "aac"],
    "opus.webm": [*tone, "-c:a", "libopus"],
    "vorbis.ogg": [*tone, *(["-c:a", "libvorbis"] if " libvorbis " in encoders else ["-c:a", "vorbis", "-strict", "-2", "-ac", "2"])],
    "mp3.mp3": [*tone, "-c:a", "libmp3lame"],
    "flac.flac": [*tone, "-c:a", "flac"],
    "ac3.mkv": [*tone, "-c:a", "ac3"],
    "eac3.mkv": [*tone, "-c:a", "eac3"],
    "wav.wav": [*tone],
}.items():
    run(big, *how, file, quiet=False)
for n, (c, s) in enumerate([("red", "300x500"), ("green", "300x500"), ("blue", "300x500")]):
    run(big, "-f", "lavfi", "-i", f"color=c={c}:s={s}", "-frames:v", "1", f"{n}.jpg", quiet=False)
for f in ("png", "gif", "bmp"):
    run(big, "-f", "lavfi", "-i", "testsrc2=s=200x100", "-frames:v", "1", f"still.{f}", quiet=False)
# Not every complete ffmpeg writes these.
pathlib.Path("still.webp").write_bytes(base64.b64decode("UklGRoYAAABXRUJQVlA4IHoAAACQCACdASrIAGQAPpFIoUylpCMiIGgAsBIJaW7hdgEHHAfgAAA7odVSbJiHVUmyYh1VJsmIdVSbJiHVUmyYh1VJsmIdVSbJiHVUmyYWAAD+/vDX//9ZX8yv5lf75H//xu3GG++vS+YUuEwVvv4au5LxlIFyyKQvggAAAA=="))
pathlib.Path("c.srt").write_text("1\n00:00:01,000 --> 00:00:03,000\nHello – হ্যালো\n\n2\n00:00:04,000 --> 00:00:05,000\nBye\n", "utf-8")
pathlib.Path("list.txt").write_text("ffconcat version 1.0\n" + "".join(f"file '{n}.jpg'\nduration 2.000\n" for n in (0, 1, 2, 2)))
run(big, "-i", "h264.mp4", "-i", "aac.m4a", "-c", "copy", "va.mp4", quiet=False)
pathlib.Path("k.bin").write_bytes(b"0123456789abcdef")
pathlib.Path("k.info").write_text("k.bin\nk.bin\n")
hls = ["-i", "va.mp4", "-c", "copy", "-hls_time", "2", "-hls_list_size", "0"]
run(big, *hls, "ts.m3u8", quiet=False)
run(big, *hls, "-hls_segment_type", "fmp4", "-hls_fmp4_init_filename", "fi.mp4", "-hls_segment_filename", "f%d.m4s", "f.m3u8", quiet=False)
run(big, *hls, "-hls_key_info_file", "k.info", "-hls_segment_filename", "e%d.ts", "e.m3u8", quiet=False)
run(big, "-i", "va.mp4", "-c", "copy", "-f", "dash", "d.mpd", quiet=False)

# ---- Picture and sound into one file
about = ["-metadata", "title=A Song", "-metadata", "artist=Some One", "-metadata", "comment=x", "-metadata", "encoder=QuickTube"]
join = ["-map", "0:v:0", "-map", "1:a:0?", "-map_metadata", "-1", "-c", "copy"]
fast = ["-movflags", "+faststart"]
for v, a, out, want in [
    ("h264.mp4", "aac.m4a", "j1.mp4", "h264 aac"),
    ("h264.mp4", "opus.webm", "j2.mp4", "h264 opus"),
    ("hevc.mp4", "aac.m4a", "j3.mp4", "hevc aac"),
    ("av1.mp4", "opus.webm", "j4.mp4", "av1 opus"),
    ("vp9.webm", "aac.m4a", "j5.mp4", "vp9 aac"),
    ("vp9.webm", "opus.webm", "j6.webm", "vp9 opus"),
    ("av1.mp4", "opus.webm", "j7.webm", "av1 opus"),
    ("vp8.webm", "vorbis.ogg", "j8.webm", "vp8 vorbis"),
    ("vp9.webm", "aac.m4a", "j9.mkv", "vp9 aac"),
    ("h264.mp4", "aac.m4a", "j10.mov", "h264 aac"),
]:
    d = job(f"join {v} + {a} into {out}", want, 6, "-i", v, "-i", a, *join, *about, *(fast if out.endswith(("mp4", "mov")) else []), out=out)
    if d:
        tags = {k.lower(): x for k, x in d["format"].get("tags", {}).items()}
        ok(f"title inside {out}", tags.get("title") == "A Song", tags.get("title"))
job("sound converted for WebM", "vp9 opus", 6, "-i", "vp9.webm", "-i", "aac.m4a", *join, "-c:a", "libopus", "-b:a", "192k", out="c1.webm")
job("sound converted for MP4", "h264 aac", 6, "-i", "h264.mp4", "-i", "vorbis.ogg", *join, "-c:a", "aac", "-b:a", "192k", out="c2.mp4")
# Captions and a second language
for out, codec, want in [("s.mp4", "mov_text", "mov_text"), ("s.webm", "webvtt", "webvtt"), ("s.mkv", "srt", "subrip")]:
    v, a, w = ("vp9.webm", "opus.webm", "vp9 opus opus") if out == "s.webm" else ("h264.mp4", "aac.m4a", "h264 aac aac")
    d = job(f"captions and two languages in {out}", f"{w} {want}", 6, "-i", v, "-i", a, "-i", a, "-i", "c.srt", "-map", "0:v:0", "-map", "1:a:0?",
            "-map", "2:a:0", "-map", "3:s:0", "-map_metadata", "-1", "-c", "copy", "-c:s", codec, "-metadata:s:a:0", "language=eng",
            "-metadata:s:a:1", "language=hin", "-disposition:a:1", "0", "-metadata:s:s:0", "language=eng", out=out)
    if d:
        ok(f"languages in {out}", [s.get("tags", {}).get("language") for s in d["streams"][1:]] == ["eng", "hin", "eng"])
        ok(f"caption text in {out}", "হ্যালো" in run(mine, "-i", out, "-map", "0:s:0", "-f", "srt", "pipe:1").decode())
# Only a part, from a file and over the network
job("cut a file", "h264 aac", 3, "-ss", "2.000", "-to", "5.000", "-i", "h264.mp4", "-ss", "2.000", "-to", "5.000", "-i", "aac.m4a", *join,
    "-avoid_negative_ts", "make_zero", *fast, out="cut.mp4")


class Site(http.server.BaseHTTPRequestHandler):
    """Sends files, or the parts of them asked for, as real sites do."""

    protocol_version = "HTTP/1.1"

    def do_GET(self):
        file = pathlib.Path(tmp.name, os.path.basename(self.path))
        if not file.is_file():
            return self.send_error(404)
        data = file.read_bytes()
        asked = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        first, last = (int(asked[1]), min(int(asked[2] or len(data)), len(data) - 1)) if asked else (0, len(data) - 1)
        if first > last:
            return self.send_error(416)
        self.send_response(206 if asked else 200)
        if asked:
            self.send_header("Content-Range", f"bytes {first}-{last}/{len(data)}")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(last - first + 1))
        self.end_headers()
        with contextlib.suppress(OSError):
            self.wfile.write(data[first : last + 1])

    def log_message(self, *_):
        pass


web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
web.daemon_threads = True
threading.Thread(target=web.serve_forever, daemon=True).start()
base = f"http://127.0.0.1:{web.server_port}"
job("cut over HTTP", "h264 aac", 3, "-ss", "2.000", "-to", "5.000", "-i", f"{base}/va.mp4", "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy",
    "-avoid_negative_ts", "make_zero", out="cut2.mp4")
# Streams
local = ["-allowed_extensions", "ALL", "-protocol_whitelist", "file,crypto,data"]
for f, what in [("ts", "MPEG-TS"), ("f", "fMP4"), ("e", "encrypted")]:
    job(f"HLS, {what}", "h264 aac", 6, *local, "-i", f"{f}.m3u8", "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", *fast, out=f"hls-{f}.mp4")
job("HLS over HTTP", "h264 aac", 6, "-i", f"{base}/ts.m3u8", "-c", "copy", out="hls-web.mp4")
job("DASH over HTTP", "h264 aac", 6, "-i", f"{base}/d.mpd", "-c", "copy", out="dash.mp4")
# Sound
sound = ["-map", "0:a:0", "-vn", "-map_metadata", "-1"]
for src in ("aac.m4a", "opus.webm", "vorbis.ogg", "mp3.mp3", "flac.flac", "wav.wav", "ac3.mkv", "eac3.mkv", "va.mp4", "ts.m3u8"):
    more = local if src.endswith("m3u8") else []
    job(f"{src} to MP3", "mp3", 6, *more, "-i", src, *sound, "-c:a", "libmp3lame", "-b:a", "192k", *about, "-id3v2_version", "3", out="o.mp3")
for out, want, how in [
    ("o.m4a", "aac", ["-c:a", "aac", "-b:a", "192k", *about, "-f", "ipod", *fast]),
    ("o.aac", "aac", ["-c:a", "aac", "-b:a", "192k", *about, "-f", "adts"]),
    ("o.opus", "opus", ["-c:a", "libopus", "-b:a", "192k", *about]),
    ("o.ogg", "opus", ["-c:a", "libopus", "-b:a", "192k", *about]),
    ("o.webm", "opus", ["-c:a", "libopus", "-b:a", "192k", *about]),
    ("o.flac", "flac", ["-c:a", "flac", "-sample_fmt", "s16", *about]),
    ("o.wav", "pcm_s16le", ["-c:a", "pcm_s16le", *about]),
]:
    for src in ("mp3.mp3", "opus.webm"):
        job(f"{src} to {out}", want, None if out == "o.aac" else 6, "-i", src, *sound, *how, out=out)
for src, out, want in [("va.mp4", "k.m4a", "aac"), ("mp3.mp3", "k.mp3", "mp3"), ("o.opus", "k.opus", "opus"), ("flac.flac", "k.flac", "flac")]:
    job(f"the sound of {src} as it is", want, 6, "-i", src, "-vn", "-map", "0:a:0", "-c:a", "copy", out=out)
# A cover, as MP3 and M4A hold it, and its picture out again
for src, out, more in [("mp3.mp3", "cover.mp3", ["-id3v2_version", "3"]), ("aac.m4a", "cover.m4a", []), ("flac.flac", "cover.flac", [])]:
    job(f"cover into {out}", f"{out[6:].replace('m4a', 'aac')} mjpeg", 6, "-i", src, "-i", "0.jpg", "-map", "0:a", "-map", "1:v", "-c", "copy",
        "-disposition:v:0", "attached_pic", *more, *about, out=out)
    job(f"cover out of {out}", "mjpeg", None, "-i", out, "-an", "-frames:v", "1", "-vf", "scale='min(720,iw)':-2", "-q:v", "4", out="t.jpg")
# Photos with music
job("slide show", "h264 aac", 6, "-f", "concat", "-safe", "0", "-i", "list.txt", "-i", "mp3.mp3", "-map", "0:v:0", "-map", "1:a:0", "-r", "30",
    "-pix_fmt", "yuv420p", "-c:v", "libx264", "-b:v", "2500k", "-c:a", "aac", "-b:a", "192k", "-t", "6.000", *about, *fast, out="slides.mp4")
job("slide show without x264", "mpeg4 aac", 6, "-f", "concat", "-safe", "0", "-i", "list.txt", "-i", "mp3.mp3", "-map", "0:v:0", "-map", "1:a:0",
    "-r", "30", "-pix_fmt", "yuv420p", "-c:v", "mpeg4", "-b:v", "2500k", "-c:a", "aac", "-t", "6.000", out="slides4.mp4")
# Small pictures of videos and photos
for src in ("h264.mp4", "hevc.mp4", "vp9.webm", "vp8.webm", "av1.mp4", "av1ten.mkv", "mpeg4.avi", "flash.flv", "still.png", "still.webp", "still.gif", "still.bmp"):
    at = [] if src.startswith("still") else ["-ss", "2.00"]
    job(f"picture of {src}", "mjpeg", None, *at, "-i", src, "-an", "-frames:v", "1", "-vf", "scale='min(720,iw)':-2", "-q:v", "4", out="t.jpg")
b = run(mine, "-ss", "3.00", "-i", f"{base}/va.mp4", "-map", "0:v:0", "-an", "-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "5", "-f", "mjpeg", "pipe:1")
ok("picture at a moment, over HTTP", b[:2] == b"\xff\xd8" and len(b) > 200, f"{len(b)} bytes")
# How the app reads what a file holds, and the version
r = subprocess.run([mine, "-hide_banner", "-i", "va.mp4"], capture_output=True, stdin=subprocess.DEVNULL).stderr.decode()
ok("description", "Duration: 00:00:06" in r and "Video: h264" in r and "320x180" in r and "Audio: aac" in r)
r = subprocess.run([mine, "-version"], capture_output=True, stdin=subprocess.DEVNULL).stdout.decode()
ok("version", r.startswith("ffmpeg version ") and r.split()[2][0].isdigit(), r.splitlines()[0])
# Secure addresses, with the system's own certificates; needs the internet
if "--offline" not in sys.argv:
    page = lambda u: subprocess.run([mine, "-hide_banner", "-loglevel", "error", "-tls_verify", "1", "-i", u], capture_output=True, stdin=subprocess.DEVNULL).stderr.decode()
    # What comes isn't a video, but it came.
    came = lambda t: "Invalid data" in t or "At least one output" in t
    t = page("https://github.com/robots.txt")
    ok("HTTPS", came(t), t.strip().splitlines()[-1:])
    t = page("https://expired.badssl.com/")
    ok("HTTPS with an expired certificate is refused", t and not came(t), t.strip().splitlines()[-1:])

# ---- The player
if player:
    # Beside the player, as in the app, where Windows also finds the libraries it needs.
    beside = player.parent if (player.parent / "libmpv-2.dll").exists() else media
    lib = str(beside / ("libmpv-2.dll" if os.name == "nt" else "libmpv.2.dylib" if sys.platform == "darwin" else "libmpv.so.2"))
    films = {}
    for v, name in [("h264.mp4", "h264"), ("vp9.webm", "vp9"), ("av1.mp4", "av1"), ("hevc.mp4", "hevc")]:
        for a, sort in [("aac.m4a", "aac"), ("opus.webm", "opus")]:
            run(big, "-t", "3", "-i", v, "-t", "3", "-i", a, "-map", "0:v", "-map", "1:a", "-c", "copy", f"p-{name}-{sort}.mkv", quiet=False)
            films[f"p-{name}-{sort}.mkv"] = (name, sort)
    films[f"{base}/va.mp4"] = ("h264", "aac")
    films[f"{base}/ts.m3u8"] = ("h264", "aac")
    secure = "https://interactive-examples.mdn.mozilla.net/media/cc0-videos/flower.mp4"
    if "--offline" not in sys.argv:
        if subprocess.run(["curl", "-fsS", "-o", os.devnull, secure]).returncode:
            print("note: the film for HTTPS isn't there, not played")
        else:
            films[secure] = ("h264", "aac")
    for how in ("null", "gl"):
        for f, (v, a) in films.items():
            place = f if "://" in f else str(pathlib.Path(tmp.name, f).resolve())
            r = subprocess.run([str(player), lib, how, place, v, a], capture_output=True, stdin=subprocess.DEVNULL)
            if r.returncode == 3:
                print(f"note: {r.stderr.decode().strip()}, nothing drawn")
                if "--need-gl" in sys.argv:
                    failed.append("OpenGL")
                break
            text = " | ".join((r.stdout + r.stderr).decode(errors="replace").split("\n"))
            ok(f"plays {f.replace(base, 'http:/')} ({how})", r.returncode == 0, text)

web.shutdown()
os.chdir(media)
print(f"{count - len(failed)} of {count} passed" + (f"; failed: {', '.join(failed)}" if failed else ""))
sys.exit(bool(failed))
