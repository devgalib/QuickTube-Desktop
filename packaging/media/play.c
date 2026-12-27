// play LIBRARY gl|null FILE [PICTURE SOUND]: loads the player library as the app does and plays a file or address to its
// end. PICTURE and SOUND are the codecs expected. With "gl" every picture is drawn through OpenGL, as in the app, and the
// middle one must not be blank; decoding on the graphics card is tried first, and where there is none it has to go on
// without. With "null" any message of an error is a failure.   Windows: cc play.c -lopengl32 -lgdi32 -luser32
//   macOS: cc play.c -framework OpenGL   anything else: only "null".
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#include <GL/gl.h>
#define SYM(l, n) (void *)GetProcAddress(l, n)
static void nap(void) { Sleep(1); }
static double now(void) { return GetTickCount64() / 1000.0; }
static HMODULE gl_lib;
static void *find(void *c, const char *n) {
  void *p = (void *)wglGetProcAddress(n);
  return p ? p : SYM(gl_lib, n);
}
static int context(void) {
  gl_lib = GetModuleHandleA("opengl32.dll");
  HWND w = CreateWindowA("STATIC", "play", WS_POPUP, 0, 0, 320, 180, 0, 0, GetModuleHandleA(0), 0);
  HDC dc = GetDC(w);
  PIXELFORMATDESCRIPTOR d = {sizeof d, 1, PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER, PFD_TYPE_RGBA, 32};
  if (!SetPixelFormat(dc, ChoosePixelFormat(dc, &d), &d)) return 0;
  HGLRC c = wglCreateContext(dc);
  return c && wglMakeCurrent(dc, c);
}
#else
#include <dlfcn.h>
#include <time.h>
#include <unistd.h>
#define SYM(l, n) dlsym(l, n)
static void nap(void) { usleep(1000); }
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
#ifdef __APPLE__
#define GL_SILENCE_DEPRECATION
#include <OpenGL/OpenGL.h>
#include <OpenGL/gl3.h>
static void *find(void *c, const char *n) { return dlsym(RTLD_DEFAULT, n); }
static int context(void) {
  CGLPixelFormatAttribute a[] = {kCGLPFAOpenGLProfile, (CGLPixelFormatAttribute)kCGLOGLPVersion_3_2_Core, 0};
  CGLPixelFormatObj f; GLint n; CGLContextObj c;
  return !CGLChoosePixelFormat(a, &f, &n) && f && !CGLCreateContext(f, 0, &c) && !CGLSetCurrentContext(c);
}
#else
#define NO_GL
#endif
#endif

typedef struct { int id, error; uint64_t reply; void *data; } Event;
typedef struct { int kind; void *data; } Param;
typedef struct { const char *prefix, *level, *text; } Log;
typedef struct { int reason, error; } End;
typedef struct { void *(*get)(void *, const char *); void *ctx; } GlInit;
typedef struct { int fbo, w, h, format; } Fbo;

int main(int n, char **a) {
  if (n < 4) return 2;
#ifdef _WIN32
  HMODULE l = LoadLibraryA(a[1]);
  if (!l) { fprintf(stderr, "not loaded: %lu\n", GetLastError()); return 1; }
#else
  void *l = dlopen(a[1], RTLD_NOW);
  if (!l) { fprintf(stderr, "%s\n", dlerror()); return 1; }
#endif
#define F(r, name, ...) r (*name)(__VA_ARGS__) = (r (*)(__VA_ARGS__))SYM(l, "mpv_" #name); if (!name) { fprintf(stderr, "no mpv_" #name "\n"); return 1; }
  F(unsigned long, client_api_version, void)
  F(void *, create, void)
  F(int, initialize, void *)
  F(int, set_option_string, void *, const char *, const char *)
  F(int, request_log_messages, void *, const char *)
  F(int, command, void *, const char **)
  F(char *, get_property_string, void *, const char *)
  F(Event *, wait_event, void *, double)
  F(const char *, error_string, int)
  F(int, render_context_create, void **, void *, Param *)
  F(uint64_t, render_context_update, void *)
  F(int, render_context_render, void *, Param *)
  F(void, render_context_report_swap, void *)
  F(void, render_context_free, void *)
  F(void, terminate_destroy, void *)
  unsigned long api = client_api_version();
  if (api >> 16 != 2) { fprintf(stderr, "client API %lu\n", api >> 16); return 1; }
  int gl = !strcmp(a[2], "gl"), bad = 0, w = 320, h = 180, shown = 0, seen = 0;
  void *m = create(), *r = 0;
  const char *o[][2] = {{"config", "no"}, {"terminal", "no"}, {"vo", gl ? "libmpv" : "null"}, {"ao", "null"}, {"hwdec", gl ? "auto-safe" : "no"},
    {"tls-verify", "yes"}, {"network-timeout", "30"}, {"af", "@eq:lavfi=[equalizer=f=60:t=o:w=1:g=3.0]"}};
  for (unsigned i = 0; i < sizeof o / sizeof *o; i++)
    if (set_option_string(m, o[i][0], o[i][1]) < 0) { fprintf(stderr, "option %s refused\n", o[i][0]); return 1; }
  request_log_messages(m, "warn");
  if (initialize(m) < 0) { fprintf(stderr, "doesn't start\n"); return 1; }
#ifndef NO_GL
  Fbo to = {0, w, h, 0};
  void (*bind)(unsigned, unsigned) = 0;
  if (gl) {
    if (!context()) { fprintf(stderr, "no OpenGL here\n"); return 3; }
    printf("OpenGL %s, %s\n", glGetString(GL_VERSION), glGetString(GL_RENDERER));
    GlInit g = {find, 0};
    Param p[] = {{1, "opengl"}, {2, &g}, {0, 0}};
    int e = render_context_create(&r, m, p);
    if (e < 0) { fprintf(stderr, "no drawing: %s\n", error_string(e)); return 1; }
    unsigned tex, fbo;
    void (*gen)(int, unsigned *) = (void (*)(int, unsigned *))find(0, "glGenFramebuffers");
    void (*attach)(unsigned, unsigned, unsigned, unsigned, int) = (void (*)(unsigned, unsigned, unsigned, unsigned, int))find(0, "glFramebufferTexture2D");
    bind = (void (*)(unsigned, unsigned))find(0, "glBindFramebuffer");
    glGenTextures(1, &tex); glBindTexture(GL_TEXTURE_2D, tex);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
    gen(1, &fbo); bind(0x8D40, fbo); attach(0x8D40, 0x8CE0, GL_TEXTURE_2D, tex, 0); bind(0x8D40, 0);
    to.fbo = fbo;
  }
#else
  if (gl) return 3;
#endif
  const char *load[] = {"loadfile", a[3], 0};
  command(m, load);
  char *vc = 0, *ac = 0, *hw = 0;
  double start = now(), pos = 0;
  for (int done = 0; !done;) {
    if (now() - start > 60) { fprintf(stderr, "never ends\n"); bad = 1; break; }
    Event *e = wait_event(m, gl ? 0 : 0.2);
    if (e->id == 2) {
      Log *x = e->data;
      fprintf(stderr, "[%s] %s: %s", x->level, x->prefix, x->text);
      if (!gl && (!strcmp(x->level, "error") || !strcmp(x->level, "fatal"))) bad = 1;
    } else if (e->id == 7) {
      End *x = e->data;
      done = 1;
      if (x->reason != 0) { fprintf(stderr, "stopped (%d): %s\n", x->reason, error_string(x->error)); bad = 1; }
    }
    char *t = get_property_string(m, "time-pos");
    if (t) pos = atof(t);
    if (!vc) vc = get_property_string(m, "video-format");
    if (!ac) ac = get_property_string(m, "audio-codec-name");
    if (!hw && pos > 0.5) hw = get_property_string(m, "hwdec-current");
#ifndef NO_GL
    if (gl) {
      if (render_context_update(r) & 1) {
        int flip = 0, wait = 0;
        Param p[] = {{3, &to}, {4, &flip}, {12, &wait}, {0, 0}};
        render_context_render(r, p); render_context_report_swap(r);
        shown++;
        if (pos > 0.5 && !seen) {
          unsigned char *px = calloc(4, w * h);
          bind(0x8D40, to.fbo); glReadPixels(0, 0, w, h, GL_RGBA, GL_UNSIGNED_BYTE, px); bind(0x8D40, 0);
          int lo = 255, hi = 0;
          for (int i = 0; i < w * h * 4; i++) if (i % 4 != 3) { if (px[i] < lo) lo = px[i]; if (px[i] > hi) hi = px[i]; }
          seen = hi - lo;
          free(px);
        }
      }
      nap();
    }
#endif
  }
  printf("%s + %s, decoder %s, to %.2f s, %d pictures drawn, contrast %d\n", vc ? vc : "-", ac ? ac : "-", hw ? hw : "-", pos, shown, seen);
  if (n > 5 && (!vc || !ac || strcmp(vc, a[4]) || strcmp(ac, a[5]))) { fprintf(stderr, "expected %s + %s\n", a[4], a[5]); bad = 1; }
  if (gl && (shown < 10 || seen < 100)) { fprintf(stderr, "nothing to see\n"); bad = 1; }
  if (pos < 1) { fprintf(stderr, "not played\n"); bad = 1; }
  if (r) render_context_free(r);
  terminate_destroy(m);
  return bad;
}
