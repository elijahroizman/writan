// Samples physical memory footprint (ri_phys_footprint) of an iOS Simulator app and its WebKit
// helper processes under a given launchd_sim PID every interval_ms until SIGTERM or SIGINT.
// Pass `--check-clean <launchd_sim_pid>` to check whether any App or WebKit process is still alive.
#include <libproc.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <sys/resource.h>
#include <unistd.h>

static volatile sig_atomic_t g_stop = 0;

static void handle_signal(int sig) {
  (void)sig;
  g_stop = 1;
}

typedef struct {
  pid_t pid;
  pid_t ppid;
} ProcEntry;

static int cmp_entry(const void *a, const void *b) {
  pid_t pa = ((const ProcEntry *)a)->pid;
  pid_t pb = ((const ProcEntry *)b)->pid;
  return (pa > pb) - (pa < pb);
}

static pid_t find_ppid(const ProcEntry *entries, int count, pid_t pid) {
  int lo = 0, hi = count - 1;
  while (lo <= hi) {
    int mid = lo + (hi - lo) / 2;
    if (entries[mid].pid == pid) return entries[mid].ppid;
    if (entries[mid].pid < pid) lo = mid + 1;
    else hi = mid - 1;
  }
  return -1;
}

static int is_descendant(const ProcEntry *entries, int count, pid_t pid, pid_t root) {
  pid_t cur = pid;
  for (int depth = 0; depth < 32 && cur > 1; depth++) {
    pid_t p = find_ppid(entries, count, cur);
    if (p == root) return 1;
    if (p <= 1 || p == cur) return 0;
    cur = p;
  }
  return 0;
}

static int classify_path(const char *path) {
  if (strstr(path, "/App.app/App") != NULL) return 1;
  if (strstr(path, "com.apple.WebKit.WebContent") != NULL ||
      strstr(path, "com.apple.WebKit.GPU") != NULL ||
      strstr(path, "com.apple.WebKit.Networking") != NULL) {
    return 2;
  }
  return 0;
}

static int snapshot_procs(ProcEntry **out_entries) {
  int est = proc_listallpids(NULL, 0);
  if (est <= 0) return -1;
  int cap = est + 256;
  pid_t *pids = (pid_t *)malloc((size_t)cap * sizeof(pid_t));
  ProcEntry *entries = (ProcEntry *)malloc((size_t)cap * sizeof(ProcEntry));
  if (!pids || !entries) {
    free(pids);
    free(entries);
    return -1;
  }
  int n = proc_listallpids(pids, cap * (int)sizeof(pid_t));
  if (n <= 0) {
    free(pids);
    free(entries);
    return -1;
  }
  if (n > cap) n = cap;

  int entry_count = 0;
  for (int i = 0; i < n; i++) {
    pid_t pid = pids[i];
    if (pid <= 0) continue;
    struct proc_bsdinfo bsd;
    if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &bsd, (int)sizeof(bsd)) <= 0) continue;
    entries[entry_count].pid = pid;
    entries[entry_count].ppid = (pid_t)bsd.pbi_ppid;
    entry_count++;
  }
  free(pids);
  qsort(entries, (size_t)entry_count, sizeof(ProcEntry), cmp_entry);
  *out_entries = entries;
  return entry_count;
}

static int check_clean(pid_t root_pid) {
  ProcEntry *entries = NULL;
  int entry_count = snapshot_procs(&entries);
  if (entry_count < 0) {
    printf("{\"pids\":[],\"clean\":false,\"error\":\"process enumeration failed\"}\n");
    fflush(stdout);
    return 2;
  }
  char path[PROC_PIDPATHINFO_MAXSIZE];
  int found = 0;

  printf("{\"pids\":[");
  for (int i = 0; i < entry_count; i++) {
    pid_t pid = entries[i].pid;
    if (!is_descendant(entries, entry_count, pid, root_pid)) continue;
    if (proc_pidpath(pid, path, (uint32_t)sizeof(path)) <= 0) continue;
    if (classify_path(path) == 0) continue;
    if (found > 0) printf(",");
    printf("%d", (int)pid);
    found++;
  }
  printf("],\"clean\":%s}\n", found == 0 ? "true" : "false");
  fflush(stdout);
  free(entries);
  return found == 0 ? 0 : 1;
}

static void sample_once(
    pid_t root_pid,
    uint64_t *peak_total,
    uint64_t *peak_app,
    uint64_t *peak_web,
    int *samples,
    int *seen_app,
    int *seen_web) {
  ProcEntry *entries = NULL;
  int entry_count = snapshot_procs(&entries);
  if (entry_count <= 0) {
    free(entries);
    return;
  }

  uint64_t cur_app = 0;
  uint64_t cur_web = 0;
  int app_alive = 0;
  char path[PROC_PIDPATHINFO_MAXSIZE];

  for (int i = 0; i < entry_count; i++) {
    pid_t pid = entries[i].pid;
    if (!is_descendant(entries, entry_count, pid, root_pid)) continue;
    if (proc_pidpath(pid, path, (uint32_t)sizeof(path)) <= 0) continue;
    int kind = classify_path(path);
    if (kind == 0) continue;

    struct rusage_info_v4 ru;
    memset(&ru, 0, sizeof(ru));
    if (proc_pid_rusage(pid, RUSAGE_INFO_V4, (rusage_info_t *)&ru) != 0) continue;
    if (kind == 1) {
      app_alive = 1;
      cur_app += ru.ri_phys_footprint;
    } else {
      cur_web += ru.ri_phys_footprint;
    }
  }

  if (app_alive) {
    *seen_app = 1;
    if (cur_web > 0) *seen_web = 1;
    (*samples)++;
    uint64_t total = cur_app + cur_web;
    if (total > *peak_total) *peak_total = total;
    if (cur_app > *peak_app) *peak_app = cur_app;
    if (cur_web > *peak_web) *peak_web = cur_web;
  }

  free(entries);
}

static unsigned long long to_mb(uint64_t bytes) {
  return (unsigned long long)((bytes + (1024ULL * 1024ULL / 2ULL)) / (1024ULL * 1024ULL));
}

int main(int argc, char **argv) {
  if (argc == 3 && strcmp(argv[1], "--check-clean") == 0) {
    pid_t root_pid = (pid_t)strtol(argv[2], NULL, 10);
    if (root_pid <= 1) {
      fprintf(stderr, "Invalid launchd_sim pid: %s\n", argv[2]);
      return 2;
    }
    return check_clean(root_pid);
  }
  if (argc < 2) {
    fprintf(stderr, "Usage: %s [--check-clean] <launchd_sim_pid> [interval_ms]\n", argv[0]);
    return 2;
  }
  pid_t root_pid = (pid_t)strtol(argv[1], NULL, 10);
  long interval_ms = argc >= 3 ? strtol(argv[2], NULL, 10) : 100;
  if (root_pid <= 1) {
    fprintf(stderr, "Invalid launchd_sim pid: %s\n", argv[1]);
    return 2;
  }
  if (interval_ms < 20) interval_ms = 20;

  struct sigaction sa;
  memset(&sa, 0, sizeof(sa));
  sa.sa_handler = handle_signal;
  sigaction(SIGTERM, &sa, NULL);
  sigaction(SIGINT, &sa, NULL);

  uint64_t peak_total = 0;
  uint64_t peak_app = 0;
  uint64_t peak_web = 0;
  int samples = 0;
  int seen_app = 0;
  int seen_web = 0;

  while (!g_stop) {
    sample_once(root_pid, &peak_total, &peak_app, &peak_web, &samples, &seen_app, &seen_web);
    usleep((useconds_t)(interval_ms * 1000L));
  }
  sample_once(root_pid, &peak_total, &peak_app, &peak_web, &samples, &seen_app, &seen_web);

  printf(
      "{\"peakMb\":%llu,\"appPeakMb\":%llu,\"webPeakMb\":%llu,\"samples\":%d,\"seenApp\":%s,\"seenWeb\":%s}\n",
      to_mb(peak_total),
      to_mb(peak_app),
      to_mb(peak_web),
      samples,
      seen_app ? "true" : "false",
      seen_web ? "true" : "false");
  fflush(stdout);
  return 0;
}
