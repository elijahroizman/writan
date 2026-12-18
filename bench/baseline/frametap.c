// frametap: time screen changes and send input on an X display, the same way
// for every app. bench/baseline/driver.py runs one frametap per display and
// talks to it over stdin and stdout, one command and one JSON reply per line.
//
// Frame timing: frametap listens for XDamage events on the root window. When
// one arrives, it records CLOCK_MONOTONIC, clears the damage and copies the
// screen with XShmGetImage. A frame "changed" only when its pixels differ from
// the previous copy, so a redraw that paints the same pixels doesn't count.
// Times are taken when the damage event is read, before the copy.
//
// Commands:
//   watch TIMEOUT_MS STABLE_MS [RAW_PATH]
//       Record every changed frame until no frame has changed more than
//       0.1% of the 8x8 blocks for STABLE_MS after the first painted frame,
//       or until TIMEOUT_MS. Replies with each frame's time, how far it is
//       from the last frame, and whether it looks painted. Writes the last
//       frame to RAW_PATH as BGRX.
//   keywatch KEYS TIMEOUT_MS STABLE_MS [RAW_PATH]
//       Send KEYS, then watch as above, with the start at the key press.
//   key KEYS TIMEOUT_MS
//       Copy the screen, press and release KEYS (such as m, ctrl+End,
//       shift+Tab), then wait for the first frame whose changed pixels span
//       at least 4x4 px, which a caret blink (1-2 px wide) never does.
//   press KEYS          Send KEYS and reply with the time.
//   click X Y           Move the pointer and click button 1.
//   move X Y            Move the pointer.
//   wheel BUTTON COUNT INTERVAL_MS STABLE_MS
//       Send COUNT wheel clicks (4 up, 5 down) INTERVAL_MS apart, then
//       record frames until STABLE_MS pass with no change.
//   snap RAW_PATH       Write the current screen as BGRX.
//   quit
#define _GNU_SOURCE
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/XShm.h>
#include <X11/extensions/Xdamage.h>
#include <X11/extensions/XTest.h>
#include <X11/keysym.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ipc.h>
#include <sys/shm.h>
#include <time.h>
#include <unistd.h>

#define BLOCK 8
#define MAX_FRAMES 6000

static Display *dpy;
static Window root;
static int W, H, BW, BH, damage_base, damage_err;
static Damage damage;
static XImage *img;
static XShmSegmentInfo shm;

static int64_t now_ns(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (int64_t)ts.tv_sec * 1000000000LL + ts.tv_nsec;
}

static void grab(void) { XShmGetImage(dpy, root, img, 0, 0, AllPlanes); }

static inline uint32_t px(const uint8_t *data, int x, int y) {
  return *(const uint32_t *)(data + (size_t)y * img->bytes_per_line + (size_t)x * 4) & 0xffffff;
}

// Mean luma of each 8x8 block.
static void blocks(const uint8_t *data, uint8_t *out) {
  for (int by = 0; by < BH; by++)
    for (int bx = 0; bx < BW; bx++) {
      unsigned sum = 0, n = 0;
      for (int y = by * BLOCK; y < (by + 1) * BLOCK && y < H; y++)
        for (int x = bx * BLOCK; x < (bx + 1) * BLOCK && x < W; x++) {
          uint32_t p = px(data, x, y);
          sum += (77 * ((p >> 16) & 255) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8;
          n++;
        }
      out[by * BW + bx] = n ? sum / n : 0;
    }
}

static double block_diff(const uint8_t *a, const uint8_t *b) {
  int n = 0;
  for (int i = 0; i < BW * BH; i++) n += abs((int)a[i] - (int)b[i]) > 6;
  return (double)n / (BW * BH);
}

// Share of sampled pixels that differ from the most common color. A window
// that shows only its background color scores 0.
static double nonuniform(const uint8_t *data) {
  // Open addressing with at most half the slots used, so a probe always ends.
  // Colors past that limit (a photo) are counted in total but can't be the mode.
  enum { SLOTS = 1 << 16 };
  static uint32_t keys[SLOTS];
  static unsigned counts[SLOTS];
  memset(counts, 0, sizeof counts);
  unsigned total = 0, used = 0;
  for (int y = 0; y < H; y += 4)
    for (int x = 0; x < W; x += 4) {
      uint32_t p = px(data, x, y);
      unsigned h = (p * 2654435761u) >> 16;
      while (counts[h] && keys[h] != p) h = (h + 1) & (SLOTS - 1);
      total++;
      if (!counts[h]) {
        if (used >= SLOTS / 2) continue;
        used++;
        keys[h] = p;
      }
      counts[h]++;
    }
  unsigned best = 0;
  for (int i = 0; i < SLOTS; i++)
    if (counts[i] > best) best = counts[i];
  return total ? 1.0 - (double)best / total : 0;
}

// Wait for damage until deadline. Returns the time the event was read, or 0.
static int64_t wait_damage(int64_t deadline) {
  for (;;) {
    // Check the deadline first: an app that redraws without pause would
    // otherwise keep this loop busy forever.
    if (now_ns() >= deadline) return 0;
    while (XPending(dpy)) {
      XEvent ev;
      XNextEvent(dpy, &ev);
      if (ev.type == damage_base + XDamageNotify) {
        int64_t t = now_ns();
        // Drain the rest of the burst so one copy covers it.
        while (XPending(dpy)) XNextEvent(dpy, &ev);
        XDamageSubtract(dpy, damage, None, None);
        return t;
      }
    }
    int64_t left = deadline - now_ns();
    if (left <= 0) return 0;
    struct pollfd pfd = {ConnectionNumber(dpy), POLLIN, 0};
    poll(&pfd, 1, (int)(left / 1000000) + 1);
    if (pfd.revents & POLLIN) XEventsQueued(dpy, QueuedAfterReading);
  }
}

static void drain_damage(void) {
  XSync(dpy, False);
  while (XPending(dpy)) {
    XEvent ev;
    XNextEvent(dpy, &ev);
  }
  XDamageSubtract(dpy, damage, None, None);
  XSync(dpy, False);
}

static void write_raw(const char *path) {
  FILE *f = fopen(path, "wb");
  if (!f) return;
  fprintf(f, "BGRX %d %d %d\n", W, H, img->bytes_per_line);
  fwrite(img->data, 1, (size_t)img->bytes_per_line * H, f);
  fclose(f);
}

static void send_keys(const char *spec, int64_t *t0) {
  char buf[256];
  snprintf(buf, sizeof buf, "%s", spec);
  KeyCode codes[8];
  int n = 0;
  for (char *tok = strtok(buf, "+"); tok && n < 8; tok = strtok(NULL, "+")) {
    KeySym sym;
    if (!strcasecmp(tok, "ctrl")) sym = XK_Control_L;
    else if (!strcasecmp(tok, "shift")) sym = XK_Shift_L;
    else if (!strcasecmp(tok, "alt")) sym = XK_Alt_L;
    else sym = XStringToKeysym(tok);
    codes[n++] = XKeysymToKeycode(dpy, sym);
  }
  for (int i = 0; i < n - 1; i++) XTestFakeKeyEvent(dpy, codes[i], True, 0);
  XSync(dpy, False);
  *t0 = now_ns();
  XTestFakeKeyEvent(dpy, codes[n - 1], True, 0);
  XTestFakeKeyEvent(dpy, codes[n - 1], False, 0);
  for (int i = n - 2; i >= 0; i--) XTestFakeKeyEvent(dpy, codes[i], False, 0);
  XFlush(dpy);
}

static uint8_t *frames;
static int64_t times[MAX_FRAMES];
static double nus[MAX_FRAMES], dprev[MAX_FRAMES];

static void cmd_watch(int timeout_ms, int stable_ms, const char *raw, int64_t start) {
  if (!start) start = now_ns();
  int64_t deadline = start + (int64_t)timeout_ms * 1000000;
  int n = 0;
  int64_t last_change = 0;
  int painted = 0;
  uint8_t *prev = frames;
  grab();
  blocks((uint8_t *)img->data, frames);
  times[0] = start;
  nus[0] = nonuniform((uint8_t *)img->data);
  dprev[0] = 0;
  n = 1;
  painted = nus[0] > 0.01;
  if (painted) last_change = start;
  for (;;) {
    int64_t wait_until = deadline;
    if (painted && last_change + (int64_t)stable_ms * 1000000 < wait_until)
      wait_until = last_change + (int64_t)stable_ms * 1000000;
    int64_t t = wait_damage(wait_until);
    if (!t) break;
    if (n >= MAX_FRAMES) break;
    grab();
    uint8_t *cur = frames + (size_t)n * BW * BH;
    blocks((uint8_t *)img->data, cur);
    double d = block_diff(prev, cur);
    if (d == 0 && memcmp(prev, cur, BW * BH) == 0) continue;
    times[n] = t;
    nus[n] = nonuniform((uint8_t *)img->data);
    dprev[n] = d;
    if (nus[n] > 0.01) painted = 1;
    if (painted && d > 0.001) last_change = t;
    prev = cur;
    n++;
  }
  if (raw && *raw) write_raw(raw);
  const uint8_t *final = frames + (size_t)(n - 1) * BW * BH;
  printf("{\"start\":%lld,\"end\":%lld,\"frames\":[", (long long)start, (long long)now_ns());
  for (int i = 0; i < n; i++)
    printf("%s[%lld,%.5f,%.5f,%.5f]", i ? "," : "", (long long)times[i], nus[i], dprev[i],
           block_diff(frames + (size_t)i * BW * BH, final));
  printf("]}\n");
}

static void cmd_key(const char *spec, int timeout_ms) {
  drain_damage();
  grab();
  size_t bytes = (size_t)img->bytes_per_line * H;
  uint8_t *base = malloc(bytes);
  memcpy(base, img->data, bytes);
  int64_t t0;
  send_keys(spec, &t0);
  int64_t deadline = t0 + (int64_t)timeout_ms * 1000000;
  int64_t hit = 0, first = 0;
  int bx0 = 0, by0 = 0, bx1 = 0, by1 = 0, count = 0;
  while (!hit) {
    int64_t t = wait_damage(deadline);
    if (!t) break;
    grab();
    int x0 = W, y0 = H, x1 = -1, y1 = -1, c = 0;
    for (int y = 0; y < H; y++) {
      const uint32_t *a = (const uint32_t *)(base + (size_t)y * img->bytes_per_line);
      const uint32_t *b = (const uint32_t *)((uint8_t *)img->data + (size_t)y * img->bytes_per_line);
      for (int x = 0; x < W; x++)
        if ((a[x] ^ b[x]) & 0xffffff) {
          if (x < x0) x0 = x;
          if (x > x1) x1 = x;
          if (y < y0) y0 = y;
          if (y > y1) y1 = y;
          c++;
        }
    }
    if (c && !first) first = t;
    if (c >= 10 && x1 - x0 + 1 >= 4 && y1 - y0 + 1 >= 4) {
      hit = t;
      bx0 = x0, by0 = y0, bx1 = x1, by1 = y1, count = c;
    }
  }
  free(base);
  printf("{\"t0\":%lld,\"hit\":%lld,\"first\":%lld,\"box\":[%d,%d,%d,%d],\"pixels\":%d}\n", (long long)t0,
         (long long)hit, (long long)first, bx0, by0, bx1, by1, count);
}

static void cmd_wheel(int button, int count, int interval_ms, int stable_ms) {
  drain_damage();
  grab();
  uint8_t *prev = frames, *cur = frames + (size_t)BW * BH;
  blocks((uint8_t *)img->data, prev);
  int64_t sent[1000];
  if (count > 1000) count = 1000;
  int n = 0, i = 0;
  int64_t next = now_ns(), last_change = 0;
  printf("{\"sent\":[");
  fflush(stdout);
  // Interleave sending and frame recording so neither waits on the other.
  static int64_t ft[MAX_FRAMES];
  static double fd[MAX_FRAMES];
  for (;;) {
    int64_t t_now = now_ns();
    if (i < count && t_now >= next) {
      XTestFakeButtonEvent(dpy, button, True, 0);
      XTestFakeButtonEvent(dpy, button, False, 0);
      XFlush(dpy);
      sent[i++] = t_now;
      next += (int64_t)interval_ms * 1000000;
      continue;
    }
    int64_t until = i < count ? next : (last_change > sent[count - 1] ? last_change : sent[count - 1]) + (int64_t)stable_ms * 1000000;
    int64_t t = wait_damage(until);
    if (!t) {
      if (i < count) continue;
      break;
    }
    grab();
    blocks((uint8_t *)img->data, cur);
    double d = block_diff(prev, cur);
    if (memcmp(prev, cur, BW * BH) == 0) continue;
    if (n < MAX_FRAMES) {
      ft[n] = t;
      fd[n] = d;
      n++;
    }
    if (d > 0.001) last_change = t;
    uint8_t *tmp = prev;
    prev = cur;
    cur = tmp;
  }
  for (int k = 0; k < count; k++) printf("%s%lld", k ? "," : "", (long long)sent[k]);
  printf("],\"frames\":[");
  for (int k = 0; k < n; k++) printf("%s[%lld,%.5f]", k ? "," : "", (long long)ft[k], fd[k]);
  printf("]}\n");
}

int main(void) {
  dpy = XOpenDisplay(NULL);
  if (!dpy) {
    fprintf(stderr, "frametap: no display\n");
    return 1;
  }
  int ev, err, maj, min;
  if (!XDamageQueryExtension(dpy, &damage_base, &damage_err) || !XShmQueryExtension(dpy) ||
      !XTestQueryExtension(dpy, &ev, &err, &maj, &min)) {
    fprintf(stderr, "frametap: needs XDamage, MIT-SHM and XTest\n");
    return 1;
  }
  root = DefaultRootWindow(dpy);
  W = DisplayWidth(dpy, DefaultScreen(dpy));
  H = DisplayHeight(dpy, DefaultScreen(dpy));
  BW = (W + BLOCK - 1) / BLOCK;
  BH = (H + BLOCK - 1) / BLOCK;
  img = XShmCreateImage(dpy, DefaultVisual(dpy, DefaultScreen(dpy)), DefaultDepth(dpy, DefaultScreen(dpy)), ZPixmap,
                        NULL, &shm, W, H);
  shm.shmid = shmget(IPC_PRIVATE, (size_t)img->bytes_per_line * H, IPC_CREAT | 0600);
  shm.shmaddr = img->data = shmat(shm.shmid, NULL, 0);
  shm.readOnly = False;
  XShmAttach(dpy, &shm);
  shmctl(shm.shmid, IPC_RMID, NULL);
  damage = XDamageCreate(dpy, root, XDamageReportNonEmpty);
  frames = malloc((size_t)MAX_FRAMES * BW * BH);
  XSync(dpy, False);
  setvbuf(stdout, NULL, _IOLBF, 0);
  printf("{\"ready\":true,\"width\":%d,\"height\":%d}\n", W, H);
  char line[1024];
  while (fgets(line, sizeof line, stdin)) {
    char a[512] = "", b[512] = "";
    int x = 0, y = 0, z = 0, w = 0;
    if (sscanf(line, "watch %d %d %511s", &x, &y, a) >= 2) cmd_watch(x, y, a, 0);
    else if (sscanf(line, "keywatch %511s %d %d %511s", b, &x, &y, a) >= 3) {
      int64_t t0;
      drain_damage();
      send_keys(b, &t0);
      cmd_watch(x, y, a, t0);
    }
    else if (sscanf(line, "key %511s %d", a, &x) == 2) cmd_key(a, x);
    else if (sscanf(line, "press %511s", a) == 1) {
      int64_t t0;
      send_keys(a, &t0);
      printf("{\"t0\":%lld}\n", (long long)t0);
    } else if (sscanf(line, "click %d %d", &x, &y) == 2) {
      XTestFakeMotionEvent(dpy, -1, x, y, 0);
      XTestFakeButtonEvent(dpy, 1, True, 0);
      XTestFakeButtonEvent(dpy, 1, False, 0);
      XSync(dpy, False);
      printf("{\"t0\":%lld}\n", (long long)now_ns());
    } else if (sscanf(line, "move %d %d", &x, &y) == 2) {
      XTestFakeMotionEvent(dpy, -1, x, y, 0);
      XSync(dpy, False);
      printf("{\"t0\":%lld}\n", (long long)now_ns());
    } else if (sscanf(line, "wheel %d %d %d %d", &x, &y, &z, &w) == 4) cmd_wheel(x, y, z, w);
    else if (sscanf(line, "snap %511s", b) == 1) {
      grab();
      write_raw(b);
      printf("{\"ok\":true}\n");
    } else if (!strncmp(line, "quit", 4)) break;
    else printf("{\"error\":\"unknown command\"}\n");
  }
  return 0;
}
