// Stands in for logind's answers to polkitd, for scripts/check-linux-packages.sh, which runs a real
// polkitd in Arch's container image to check the polkit rule the Arch package adds on Omarchy.
// A container has no logind, so no process has a session. Loaded into polkitd with LD_PRELOAD,
// this gives a process a session by its name (/proc/<pid>/comm, which polkitd can read):
//
//   s-local-active  a session on seat0 that's active: someone at the machine (uid 1000)
//   s-local-idle    a session on seat0 that isn't active: a user switched away (uid 1001)
//   s-remote        a session without a seat: SSH, by the person at the machine (uid 1000)
//
// polkit counts a session as active when its user has an active session (sd_uid_get_state), so
// uid 1000 is active and uid 1001 only online. Any other process has no session. Users, their ids, the policy, the rules and polkit's
// JavaScript engine are all real. Build: cc -shared -fPIC -O2 -o fake-logind.so fake-logind.c
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <unistd.h>

static const char *session_of(pid_t pid) {
  char path[64], name[32] = "";
  snprintf(path, sizeof path, "/proc/%d/comm", (int)pid);
  FILE *f = fopen(path, "r");
  if (!f) return NULL;
  if (!fgets(name, sizeof name, f)) name[0] = 0;
  fclose(f);
  name[strcspn(name, "\n")] = 0;
  if (!strcmp(name, "s-local-active")) return "c1";
  if (!strcmp(name, "s-local-idle")) return "c2";
  if (!strcmp(name, "s-remote")) return "c3";
  return NULL;
}

static pid_t pid_of_pidfd(int fd) {
  char path[64], line[256];
  snprintf(path, sizeof path, "/proc/self/fdinfo/%d", fd);
  FILE *f = fopen(path, "r");
  if (!f) return -1;
  pid_t pid = -1;
  while (fgets(line, sizeof line, f))
    if (!strncmp(line, "Pid:", 4)) pid = (pid_t)atoi(line + 4);
  fclose(f);
  return pid;
}

// Each answer goes to stderr, which the check prints when polkit doesn't do what it expects.
#define TRACE(...) fprintf(stderr, "fake-logind: " __VA_ARGS__)

int sd_pid_get_session(pid_t pid, char **session) {
  const char *s = session_of(pid);
  TRACE("sd_pid_get_session(%d) = %s\n", (int)pid, s ? s : "none");
  if (!s) return -ENODATA;
  *session = strdup(s);
  return 0;
}

int sd_pidfd_get_session(int fd, char **session) { return sd_pid_get_session(pid_of_pidfd(fd), session); }

int sd_session_get_seat(const char *session, char **seat) {
  TRACE("sd_session_get_seat(%s)\n", session ? session : "null");
  if (!session || !strcmp(session, "c3")) return -ENODATA;
  *seat = strdup("seat0");
  return 0;
}

int sd_session_is_active(const char *session) {
  TRACE("sd_session_is_active(%s)\n", session ? session : "null");
  return session && strcmp(session, "c2") != 0;
}

int sd_session_get_state(const char *session, char **state) {
  *state = strdup(sd_session_is_active(session) ? "active" : "online");
  return 0;
}

int sd_session_get_uid(const char *session, uid_t *uid) {
  if (!session) return -ENODATA;
  *uid = strcmp(session, "c2") ? 1000 : 1001;
  return 0;
}

int sd_uid_get_state(uid_t uid, char **state) {
  TRACE("sd_uid_get_state(%u)\n", (unsigned)uid);
  *state = strdup(uid == 1000 ? "active" : "online");
  return 0;
}
