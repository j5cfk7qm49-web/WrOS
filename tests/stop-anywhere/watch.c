/* Count the calls of one program that change files under one folder, in all of
 * its threads together, and at the nth of them do what a power cut or a disk
 * does. strace can end a program at its nth call too, but it counts for each
 * thread by itself, and WrOS saves with more than one.
 *
 *     watch PID LOG FOLDER            only write the calls down
 *     watch PID LOG FOLDER kill N     end it right before call N
 *     watch PID LOG FOLDER torn N     call N writes only half, then it ends (only a plain write can)
 *     watch PID LOG FOLDER full N     no room on the disk from call N on
 *     watch PID LOG FOLDER ERRNO N    call N alone fails with this number
 *
 * DISK_LIKE says what the disk can't do. `exfat`: swap two files, or give a
 * file a second name, as on many USB sticks. `nfs`: swap two files, or stop a
 * rename at a taken name. `plain`: none of the three, as on some network drives.
 *
 * With KEEP_FLUSHED=FOLDER each file that was flushed is copied there, named
 * after its inode: what a power cut leaves of it, whatever is written next.
 *
 * With ONLY_CALLS="rename /state.toml" only calls count whose name starts with
 * the first word and that have the second one in a path.
 *
 * Linux on x86-64. LOG gets a line for each call: thread, name, 1 if it needs
 * room, what was done to it, its paths. "ready" on stdout: go on. Programs that
 * it starts aren't followed.
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ptrace.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/user.h>
#include <sys/wait.h>
#include <unistd.h>

/* f: a file descriptor. p: a path. d: a folder's descriptor, and then a path. */
static const struct call { long nr; const char *name, *args; int room; } CALLS[] = {
    {SYS_write, "write", "f", 1}, {SYS_writev, "writev", "f", 1},
    {SYS_pwrite64, "pwrite64", "f", 1}, {SYS_pwritev, "pwritev", "f", 1},
    {SYS_copy_file_range, "copy_file_range", "..f", 1}, {SYS_sendfile, "sendfile", "f", 1},
    {SYS_fallocate, "fallocate", "f", 1}, {SYS_ftruncate, "ftruncate", "f", 0},
    {SYS_truncate, "truncate", "p", 0}, {SYS_rename, "rename", "pp", 0},
    {SYS_renameat, "renameat", "d.d", 0}, {SYS_renameat2, "renameat2", "d.d", 0},
    {SYS_link, "link", "pp", 1}, {SYS_linkat, "linkat", "d.d", 1},
    {SYS_symlink, "symlink", ".p", 1}, {SYS_symlinkat, "symlinkat", ".d", 1},
    {SYS_unlink, "unlink", "p", 0}, {SYS_unlinkat, "unlinkat", "d", 0},
    {SYS_rmdir, "rmdir", "p", 0}, {SYS_mkdir, "mkdir", "p", 1}, {SYS_mkdirat, "mkdirat", "d", 1},
    {SYS_fsync, "fsync", "f", 0}, {SYS_fdatasync, "fdatasync", "f", 0},
    {SYS_fchmod, "fchmod", "f", 0}, {SYS_chmod, "chmod", "p", 0},
    {SYS_fchmodat, "fchmodat", "d", 0}, {SYS_fchown, "fchown", "f", 0},
    {SYS_utimensat, "utimensat", "d", 0}, {SYS_openat, "openat", "d", 1},
    {SYS_access, "access", "p", 0},
};

/* gone: the inode that loses its last name, if the call it is in works. */
struct thread { pid_t tid; int inside, fail, end, flushes; ino_t gone; int logged, writing; ino_t snapshot; long started; };
static struct thread threads[4096];
static int many;
static pid_t pid;
static const char *folder;

static struct thread *of(pid_t tid) {
    for (int i = 0; i < many; i++)
        if (threads[i].tid == tid) return &threads[i];
    if (many == 4096) exit(3);
    threads[many] = (struct thread){.tid = tid, .flushes = -1};
    return &threads[many++];
}

static long arg(struct user_regs_struct *r, int i) {
    long all[] = {r->rdi, r->rsi, r->rdx, r->r10, r->r8, r->r9};
    return all[i];
}

/* The file behind a descriptor. */
static void behind(int fd, char *out) {
    char at[64];
    if (fd == AT_FDCWD) snprintf(at, sizeof at, "/proc/%d/cwd", pid);
    else snprintf(at, sizeof at, "/proc/%d/fd/%d", pid, fd);
    ssize_t n = readlink(at, out, PATH_MAX - 1);
    out[n < 0 ? 0 : n] = 0;
}

static void path_at(int dirfd, long where, char *out) {
    char text[PATH_MAX] = "", dir[PATH_MAX];
    for (size_t n = 0; n < sizeof text - 1;) {
        size_t page = 4096 - ((where + n) & 4095);
        if (page > sizeof text - 1 - n) page = sizeof text - 1 - n;
        struct iovec to = {text + n, page}, from = {(void *)(where + n), page};
        if (process_vm_readv(pid, &to, 1, &from, 1, 0) <= 0) break;
        if (memchr(text + n, 0, page)) break;
        n += page;
    }
    int fd, used = 0;
    const char *rest = text;
    dir[0] = 0;
    if (sscanf(text, "/proc/self/fd/%d%n", &fd, &used) == 1) {
        behind(fd, dir);
        rest = text + used;
    } else if (text[0] != '/') {
        behind(dirfd, dir);
        strncat(dir, "/", sizeof dir - strlen(dir) - 1);
    }
    snprintf(out, PATH_MAX, "%.2000s%.2000s", dir, rest);
}

static const char *keep;

static void kept_at(ino_t inode, char *out) { snprintf(out, PATH_MAX, "%s/%lu", keep, (unsigned long)inode); }

/* Keep only bytes present before the flush. Another thread can write
 * between the kernel returning and us seeing the exit stop. */
static void pending(struct thread *t, char *out) {
    snprintf(out, PATH_MAX, "%s/pending-%d", keep, t->tid);
}

static void snapshot(struct thread *t, int fd) {
    char from[64], to[PATH_MAX], some[65536];
    snprintf(from, sizeof from, "/proc/%d/fd/%d", pid, fd);
    struct stat is;
    if (stat(from, &is) != 0) exit(5);
    if (!S_ISREG(is.st_mode) || !is.st_nlink) return;
    pending(t, to);
    t->snapshot = is.st_ino;
    /* The number is another file's already. */
    for (int i = 0; i < many; i++)
        if (threads[i].gone == is.st_ino) threads[i].gone = 0;
    FILE *in = fopen(from, "r"), *out = fopen(to, "w");
    if (!in || !out) {
        fprintf(stderr, "can't keep %s: %s\n", to, strerror(errno));
        exit(5);
    }
    for (size_t n; (n = fread(some, 1, sizeof some, in)) > 0;)
        if (fwrite(some, 1, n, out) != n) exit(5);
    if (ferror(in)) exit(5);
    fclose(in);
    if (fclose(out) != 0) exit(5);
}

/* This name goes. If it was the file's only one, its number can go to another. */
static ino_t only_name(const char *path) {
    struct stat is;
    return lstat(path, &is) != 0 || is.st_nlink > 1 ? 0 : is.st_ino;
}

static void forget(ino_t inode) {
    char at[PATH_MAX];
    kept_at(inode, at);
    if (unlink(at) && errno != ENOENT) exit(5);
    for (int i = 0; i < many; i++)
        if (threads[i].snapshot == inode) threads[i].snapshot = 0;
}

/* Half a log would look like work that was never done. */
static void written(FILE *log) {
    if (fflush(log) == 0 && !ferror(log)) return;
    fprintf(stderr, "can't write the log: %s\n", strerror(errno));
    exit(5);
}

static int missing(const char *path) { return access(path, F_OK) != 0; }

int main(int argc, char **argv) {
    if (argc != 4 && argc != 6) return 2;
    pid = atoi(argv[1]);
    FILE *log = fopen(argv[2], "w");
    keep = getenv("KEEP_FLUSHED");
    folder = argv[3];
    const char *how = argc == 6 ? argv[4] : "";
    long at = argc == 6 ? atol(argv[5]) : -1, n = 0;
    int on = 0;
    const char *like = getenv("DISK_LIKE") ? getenv("DISK_LIKE") : "";
    int exfat = !strcmp(like, "exfat"), nfs = !strcmp(like, "nfs"), plain = !strcmp(like, "plain");
    char only[PATH_MAX] = "", *part = NULL;
    if (getenv("ONLY_CALLS")) {
        snprintf(only, sizeof only, "%s", getenv("ONLY_CALLS"));
        part = strchr(only, ' ');
        if (!part) return 2;
        *part++ = 0;
    }
    if (!log) return 2;

    /* Every thread that is there, until no new one turns up. */
    char tasks[64];
    snprintf(tasks, sizeof tasks, "/proc/%d/task", pid);
    for (int more = 1; more;) {
        more = 0;
        DIR *d = opendir(tasks);
        for (struct dirent *e; d && (e = readdir(d));) {
            pid_t tid = atoi(e->d_name);
            int known = 0;
            for (int i = 0; i < many; i++) known |= threads[i].tid == tid;
            if (!tid || known) continue;
            long options = PTRACE_O_TRACESYSGOOD | PTRACE_O_TRACECLONE;
            if (ptrace(PTRACE_SEIZE, tid, 0, options) == 0) {
                of(tid);
                ptrace(PTRACE_INTERRUPT, tid, 0, 0);
                more = 1;
            }
        }
        if (d) closedir(d);
    }
    if (!many) {
        fprintf(stderr, "can't watch %d: %s\n", pid, strerror(errno));
        return 4;
    }
    /* Each of them has to stand still once, so that no call of it is missed. */
    for (int i = 0; i < many; i++) {
        int s;
        if (waitpid(threads[i].tid, &s, __WALL) > 0 && WIFSTOPPED(s))
            ptrace(PTRACE_SYSCALL, threads[i].tid, 0, 0);
    }
    puts("ready");
    fflush(stdout);

    for (int s;;) {
        pid_t tid = waitpid(-1, &s, __WALL);
        if (tid < 0) break;
        if (!WIFSTOPPED(s)) continue;
        struct thread *t = of(tid);
        int sig = WSTOPSIG(s);
        if (sig != (SIGTRAP | 0x80)) {
            int event = s >> 16;
            /* A new thread, a stop of the watching itself, or a real signal. */
            ptrace(PTRACE_SYSCALL, tid, 0, event ? 0 : sig);
            continue;
        }
        struct user_regs_struct r;
        ptrace(PTRACE_GETREGS, tid, 0, &r);
        /* The first stop of a watched thread can be the end of a call. */
        struct __ptrace_syscall_info info;
        ptrace(PTRACE_GET_SYSCALL_INFO, tid, sizeof info, &info);
        if (info.op == PTRACE_SYSCALL_INFO_EXIT) {
            if (t->writing && (long)r.rax >= 0) {
                fprintf(log, "%d\twrote\t0\t\t\t\n", tid);
                written(log);
            }
            t->writing = 0;
            if (t->snapshot) {
                char from[PATH_MAX], to[PATH_MAX];
                pending(t, from);
                kept_at(t->snapshot, to);
                if (r.rax == 0) {
                    if (rename(from, to)) exit(5);
                    /* A late exit from an older flush must not undo this one. */
                    for (int i = 0; i < many; i++)
                        if (threads[i].snapshot == t->snapshot && threads[i].started < t->started)
                            threads[i].snapshot = 0;
                } else if (unlink(from)) exit(5);
                t->snapshot = 0;
            }
            if (t->flushes >= 0 && !t->fail && r.rax == 0) {
                /* A completion is not another counted call. The file may
                 * have moved since the flush started. */
                char path[PATH_MAX];
                behind(t->flushes, path);
                fprintf(log, "%d\tflushed\t0\t\t%s\t\n", tid, path);
                written(log);
            }
            t->flushes = -1;
            if (t->gone && !t->fail && r.rax == 0) forget(t->gone);
            t->gone = 0;
            /* Linux said no by itself, so nothing came of the call. */
            if (t->logged && !t->fail && (long)r.rax < 0) {
                fprintf(log, "%d\tno\t0\t\t\t\n", tid);
                written(log);
            }
            t->logged = 0;
            if (t->fail) {
                r.rax = -t->fail;
                ptrace(PTRACE_SETREGS, tid, 0, &r);
                t->fail = 0;
            }
            if (t->end) {
                kill(pid, SIGKILL);
                break;
            }
            ptrace(PTRACE_SYSCALL, tid, 0, 0);
            continue;
        }
        const struct call *c = NULL;
        for (size_t i = 0; i < sizeof CALLS / sizeof *CALLS; i++)
            if (CALLS[i].nr == (long)r.orig_rax) c = &CALLS[i];
        char paths[2][PATH_MAX] = {"", ""};
        int room = c ? c->room : 0;
        if (c && c->nr == SYS_openat && !(r.rdx & (O_CREAT | O_TRUNC))) c = NULL;
        for (int i = 0, k = 0; c && c->args[i] && k < 2; i++) {
            if (c->args[i] == 'f') behind((int)arg(&r, i), paths[k++]);
            if (c->args[i] == 'p') path_at(AT_FDCWD, arg(&r, i), paths[k++]);
            if (c->args[i] == 'd') {
                path_at((int)arg(&r, i), arg(&r, i + 1), paths[k++]);
            }
        }
        if (c && c->nr == SYS_access) {
            if (!strncmp(paths[0], "/stop-anywhere/", 15)) {
                on = strcmp(paths[0] + 15, "begin") == 0 ? 1 : strcmp(paths[0] + 15, "end") == 0 ? 0 : on;
                fprintf(log, "%d\tmark\t0\t\t%s\t\n", tid, paths[0] + 15);
                written(log);
            }
            c = NULL;
        }
        size_t len = strlen(folder);
        if (c && on && (!strncmp(paths[0], folder, len) || !strncmp(paths[1], folder, len))) {
            if (c->nr == SYS_openat) room = (r.rdx & O_CREAT) && missing(paths[0]);
            const char *did = "";
            if (c->nr == SYS_renameat2 && r.r8 && (plain || nfs || (exfat && r.r8 != 1))) t->fail = EINVAL;
            const char *name = c->nr == SYS_renameat2 && r.r8 & 2 ? "swap" : c->name;
            if (c->nr == SYS_openat && (r.rdx & O_TRUNC)) name = "openat_trunc";
            if ((plain || exfat) && (c->nr == SYS_link || c->nr == SYS_linkat)) t->fail = EPERM;
            if (t->fail) did = "denied";
            int counts = !part || (!strncmp(c->name, only, strlen(only))
                                   && (strstr(paths[0], part) || strstr(paths[1], part)));
            n += counts;
            int end = 0;
            if (counts && n == at && !strcmp(how, "kill")) {
                did = "killed";
                end = 1;
            } else if (counts && n == at && !strcmp(how, "torn")
                       && (c->nr == SYS_write || c->nr == SYS_pwrite64)) {
                did = "torn";
                r.rdx /= 2;
                ptrace(PTRACE_SETREGS, tid, 0, &r);
                t->end = 1;
            } else if (n >= at && at > 0 && !strcmp(how, "full")) {
                if (room) {
                    did = "full";
                    t->fail = ENOSPC;
                }
            } else if (counts && n == at && atoi(how) > 0) {
                did = "failed";
                t->fail = atoi(how);
            }
            if (t->fail) {
                r.orig_rax = -1;
                ptrace(PTRACE_SETREGS, tid, 0, &r);
            }
            if (!end && !t->fail) {
                if (c->nr == SYS_fsync || c->nr == SYS_fdatasync) {
                    t->flushes = (int)arg(&r, 0);
                    t->started = n;
                    if (keep) snapshot(t, t->flushes);
                }
                /* The data-changing calls in stop.py's WRITES. */
                t->writing = c->nr == SYS_write || c->nr == SYS_writev || c->nr == SYS_pwrite64
                    || c->nr == SYS_pwritev || c->nr == SYS_copy_file_range || c->nr == SYS_sendfile
                    || c->nr == SYS_fallocate || c->nr == SYS_truncate || c->nr == SYS_ftruncate
                    || !strcmp(name, "openat_trunc");
            }
            if (keep && !end && !t->fail) {
                if (c->nr == SYS_unlink || c->nr == SYS_unlinkat) t->gone = only_name(paths[0]);
                if (!strncmp(name, "rename", 6)) t->gone = only_name(paths[1]);
            }
            fprintf(log, "%d\t%s\t%d\t%s\t%s\t%s\n", tid, name, room, did, paths[0], paths[1]);
            written(log);
            t->logged = 1;
            if (end) {
                kill(pid, SIGKILL);
                break;
            }
        }
        ptrace(PTRACE_SYSCALL, tid, 0, 0);
    }
    fclose(log);
    while (waitpid(-1, NULL, __WALL) > 0) {}
    return 0;
}
