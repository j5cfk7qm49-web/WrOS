# Neon setup recipe

Written by Neon in round 38 (2026-12-09) for its Gemini Task-mode sandbox: Debian 12, non-root,
no sudo, user and mount namespaces allowed, 2 CPUs, 7.9 GB RAM, /dev/vdb (19 GB) on $HOME,
a 4 GB overlay on / and /tmp. Every round starts from here. Kept as Neon wrote it (light
formatting only); the round prompt wins where they differ.

Since PR #216 (rounds 39-40, merged 2026-12-09) every check fits on a changed tree:

| Check | Setup that works |
|---|---|
| `rust` | build dir on the /tmp overlay, `cores = 2`, no tmpfs (peak 3.6 GB) |
| `driven` | `NIX_BUILD_TMPFS=5500M`, `cores = 1` (the /tmp overlay is too small) |
| `python` | either |
| `app` | run `nix-collect-garbage` first: its closure (LibreOffice, OpenJDK, FFmpeg) is ~6.9 GB |
| `gates` | run `nix-collect-garbage` first: the devShell is ~5.6 GB |

The Rust closure (~6.9 GB), the app closure (~6.9 GB) and the devShell (~5.6 GB) don't fit in the
store together, so run the checks in groups (rust, driven, python), then app, then gates, with
`nix-collect-garbage` between groups. Two `rust` tests fail only in this chroot and pass in CI:
`wros-boot` `unlock_pty::a_console_that_goes_away_ends_with_nothing_written` (the PTY doesn't
close) and `wros-sys` `actual_debian_findmnt_json_matches_the_storage_view_contract` (`findmnt`
can't resolve `.` after `pivot_root`). Report them, don't fix them.

Exact sequence of commands to take a fresh Neon sandbox session (Debian 12, non-root uid=1235(spark), no passwordless sudo, user+mount namespaces enabled, /dev/vdb on $HOME, 4 GiB overlay on /tmp) from nothing to running neon-check.sh:

## 1. Build the user-namespace /nix chroot helper
```sh
cat <<'EOF' > /tmp/nix-chroot.c
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/types.h>
#include <unistd.h>

static void die(const char *msg) { perror(msg); exit(1); }

static void write_file(const char *path, const char *data) {
    int fd = open(path, O_WRONLY);
    if (fd < 0) die(path);
    if (write(fd, data, strlen(data)) < 0) die(path);
    close(fd);
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <nix-dir> <cmd> [args...]\n", argv[0]);
        return 2;
    }
    const char *nix_dir = argv[1];
    uid_t uid = getuid();
    gid_t gid = getgid();
    char cwd[PATH_MAX];
    if (!getcwd(cwd, sizeof(cwd))) die("getcwd");
    if (mkdir(nix_dir, 0755) < 0 && errno != EEXIST) die("mkdir nix_dir");
    if (unshare(CLONE_NEWUSER | CLONE_NEWNS) < 0) die("unshare");

    char buf[128];
    write_file("/proc/self/setgroups", "deny");
    snprintf(buf, sizeof(buf), "%d %d 1\n", uid, uid);
    write_file("/proc/self/uid_map", buf);
    snprintf(buf, sizeof(buf), "%d %d 1\n", gid, gid);
    write_file("/proc/self/gid_map", buf);

    if (mount(NULL, "/", NULL, MS_REC | MS_PRIVATE, NULL) < 0) die("mount MS_PRIVATE");
    char rootdir[] = "/tmp/nix-chroot-XXXXXX";
    if (!mkdtemp(rootdir)) die("mkdtemp");
    if (mount("tmpfs", rootdir, "tmpfs", 0, NULL) < 0) die("mount tmpfs");

    DIR *d = opendir("/");
    if (!d) die("opendir /");
    struct dirent *ent;
    while ((ent = readdir(d)) != NULL) {
        if (!strcmp(ent->d_name, ".") || !strcmp(ent->d_name, "..") || !strcmp(ent->d_name, "nix"))
            continue;
        char src[PATH_MAX], dst[PATH_MAX];
        snprintf(src, sizeof(src), "/%s", ent->d_name);
        snprintf(dst, sizeof(dst), "%s/%s", rootdir, ent->d_name);
        struct stat st;
        if (lstat(src, &st) < 0) continue;
        if (S_ISLNK(st.st_mode)) {
            char linkbuf[PATH_MAX];
            ssize_t len = readlink(src, linkbuf, sizeof(linkbuf) - 1);
            if (len < 0) continue;
            linkbuf[len] = '\0';
            if (symlink(linkbuf, dst) < 0) die("symlink");
        } else if (S_ISDIR(st.st_mode)) {
            if (mkdir(dst, 0755) < 0) die("mkdir dst");
            if (mount(src, dst, NULL, MS_BIND | MS_REC, NULL) < 0)
                fprintf(stderr, "warn: bind %s failed: %s\n", src, strerror(errno));
        } else if (S_ISREG(st.st_mode)) {
            int fd = open(dst, O_CREAT | O_WRONLY, 0644);
            if (fd >= 0) close(fd);
            mount(src, dst, NULL, MS_BIND, NULL);
        }
    }
    closedir(d);

    char nix_dst[PATH_MAX];
    snprintf(nix_dst, sizeof(nix_dst), "%s/nix", rootdir);
    if (mkdir(nix_dst, 0755) < 0) die("mkdir /nix");
    if (mount(nix_dir, nix_dst, NULL, MS_BIND | MS_REC, NULL) < 0) die("mount /nix");

    char oldroot[PATH_MAX];
    snprintf(oldroot, sizeof(oldroot), "%s/.oldroot", rootdir);
    if (mkdir(oldroot, 0755) < 0) die("mkdir .oldroot");

    if (chdir(rootdir) < 0) die("chdir rootdir");
    if (syscall(SYS_pivot_root, ".", ".oldroot") < 0) die("pivot_root");
    if (chdir("/") < 0) die("chdir /");
    if (umount2("/.oldroot", MNT_DETACH) < 0) die("umount .oldroot");
    rmdir("/.oldroot");

    const char *tmpfs_size = getenv("NIX_BUILD_TMPFS");
    if (tmpfs_size && tmpfs_size[0] != '\0') {
        if (mkdir("/tmp/nix-build-tmp", 0755) < 0 && errno != EEXIST) die("mkdir /tmp/nix-build-tmp");
        char opts[128];
        snprintf(opts, sizeof(opts), "size=%s", tmpfs_size);
        if (mount("tmpfs", "/tmp/nix-build-tmp", "tmpfs", 0, opts) < 0) die("mount tmpfs build-dir");
    }

    if (chdir(cwd) < 0) chdir("/");
    execvp(argv[2], &argv[2]);
    die("execvp");
}
EOF
gcc -O2 -Wall -o /tmp/nix-chroot /tmp/nix-chroot.c
```

## 2. Install single-user Nix into $HOME/nix
```sh
mkdir -p "$HOME/nix" /tmp/nix-build-tmp
curl -A 'Mozilla/5.0 (compatible; Google-Agent; +https://developers.google.com/crawling/docs/crawlers-fetchers/google-agent)' \
  -L https://nixos.org/nix/install -o /tmp/nix-install.sh
/tmp/nix-chroot "$HOME/nix" env USER=spark bash /tmp/nix-install.sh --no-daemon --yes
rm -f /tmp/nix-install.sh
```

## 3. Configure ~/.config/nix/nix.conf

Put build-dir on /tmp/nix-build-tmp (the separate 3.7 GiB overlay, not /dev/vdb where /nix/store already takes 6.8 GiB):

```sh
mkdir -p "$HOME/.config/nix"
cat <<'EOF' > "$HOME/.config/nix/nix.conf"
substitute = true
substituters = https://cache.nixos.org https://wros.cachix.org
trusted-public-keys = cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY= wros.cachix.org-1:KFVSUPmJI4jpdpXrnoDZdgZ34DwDi7Xum3C25VocojM=
build-dir = /tmp/nix-build-tmp
max-jobs = 1
cores = 1
user-agent-suffix = (compatible; Google-Agent; +https://developers.google.com/crawling/docs/crawlers-fetchers/google-agent)
EOF
```

## 4. Clone WrOS and run checks

Required environment variables inside /tmp/nix-chroot:

USER=spark (required by nix.sh when USER is unset in non-login shells)

REMY_SHELL_EXPLICIT_CWD=1 (prevents /home/spark/.bashrc from running cd /working_dir inside nix develop)

TMPDIR=/tmp/nix-build-tmp (belt-and-suspenders alongside build-dir)

Optional: NIX_BUILD_TMPFS=5500M (mounts a 5.4 GiB RAM tmpfs on /tmp/nix-build-tmp inside the chroot if a build needs 3.7–5.4 GiB)

```sh
git clone --branch neon/prompts --single-branch https://github.com/j5cfk7qm49-web/WrOS.git neon-prompts
git clone --branch development --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros

/tmp/nix-chroot "$HOME/nix" env USER=spark REMY_SHELL_EXPLICIT_CWD=1 TMPDIR=/tmp/nix-build-tmp \
  bash -c 'source "$HOME/.nix-profile/etc/profile.d/nix.sh" && cd wros && bash ../neon-prompts/neon-check.sh . all'
```

(Remember to git add any new files before running neon-check.sh, and avoid staging neon-checks/.)

## 5. Cleanup between rounds
```sh
rm -rf /tmp/nix-build-tmp/* wros/neon-checks
/tmp/nix-chroot "$HOME/nix" env USER=spark \
  bash -c 'source "$HOME/.nix-profile/etc/profile.d/nix.sh" && nix-collect-garbage'
```

(Warning: nix-collect-garbage deletes unrooted store paths including rust-suite's 6.8 GiB closure, which will be re-downloaded from cache.nixos.org and wros.cachix.org on the next check. Run it only when /dev/vdb free space drops below ~2 GiB or between major toolchain bumps.)
