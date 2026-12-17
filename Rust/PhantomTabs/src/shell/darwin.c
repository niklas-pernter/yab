// Keep platform structs, ioctl numbers, ancillary message alignment and
// the async-signal-safe child path in the Darwin SDK's own types.
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <string.h>
#include <sys/event.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>
#include <util.h>

// A long-lived child must never retain the profile flock, other terminals'
// descriptors, WebKit resources or browser control sockets across a quit.
int phantom_pty_spawn(int listener, char *const argv[], char *const env[], pid_t *pid) {
    posix_spawnattr_t attr;
    posix_spawn_file_actions_t files;
    int error = posix_spawnattr_init(&attr);
    if (error) return error;
    error = posix_spawn_file_actions_init(&files);
    if (!error) {
        error = posix_spawnattr_setflags(&attr, POSIX_SPAWN_CLOEXEC_DEFAULT);
        if (!error) error = posix_spawn_file_actions_adddup2(&files, listener, STDIN_FILENO);
        if (!error) error = posix_spawn_file_actions_addopen(&files, STDOUT_FILENO, "/dev/null", O_WRONLY, 0);
        if (!error) error = posix_spawn_file_actions_adddup2(&files, STDOUT_FILENO, STDERR_FILENO);
        if (!error) error = posix_spawn(pid, argv[0], &files, &attr, argv, env);
        posix_spawn_file_actions_destroy(&files);
    }
    posix_spawnattr_destroy(&attr);
    return error;
}

void phantom_pty_reap(pid_t pid) {
    while (waitpid(pid, NULL, 0) == -1 && errno == EINTR) {}
}

int phantom_pty_peer(int socket) {
    uid_t uid;
    gid_t gid;
    int one = 1;
    return !getpeereid(socket, &uid, &gid) && uid == geteuid() &&
        !setsockopt(socket, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof one);
}

int phantom_pty_send(int socket, int master, pid_t shell) {
    struct iovec data = { &shell, sizeof shell };
    char control[CMSG_SPACE(sizeof(int))] = {0};
    struct msghdr message = { .msg_iov = &data, .msg_iovlen = 1,
        .msg_control = control, .msg_controllen = sizeof control };
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    header->cmsg_level = SOL_SOCKET;
    header->cmsg_type = SCM_RIGHTS;
    header->cmsg_len = CMSG_LEN(sizeof(int));
    memcpy(CMSG_DATA(header), &master, sizeof master);
    return sendmsg(socket, &message, 0) == sizeof shell;
}

int phantom_pty_receive(int socket, pid_t *shell) {
    struct iovec data = { shell, sizeof *shell };
    char control[CMSG_SPACE(sizeof(int))] = {0};
    struct msghdr message = { .msg_iov = &data, .msg_iovlen = 1,
        .msg_control = control, .msg_controllen = sizeof control };
    ssize_t size = recvmsg(socket, &message, MSG_WAITALL);
    if (size < 0) return -1;
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    if (!header || header->cmsg_level != SOL_SOCKET || header->cmsg_type != SCM_RIGHTS ||
        header->cmsg_len < CMSG_LEN(sizeof(int))) return -1;
    int master;
    memcpy(&master, CMSG_DATA(header), sizeof master);
    if (size != sizeof *shell || *shell <= 1 || message.msg_flags & MSG_CTRUNC ||
        fcntl(master, F_SETFD, FD_CLOEXEC) == -1 || !isatty(master)) {
        close(master);
        return -1;
    }
    return master;
}

pid_t phantom_pty_start(int *master, const char *path, const char *name,
                       unsigned short rows, unsigned short cols) {
    struct winsize size = { .ws_row = rows, .ws_col = cols };
    if (setsid() == -1 || fcntl(STDIN_FILENO, F_SETFD, FD_CLOEXEC) == -1) return -1;
    pid_t pid = forkpty(master, NULL, NULL, &size);
    if (pid == 0) {
        signal(SIGPIPE, SIG_DFL);
        signal(SIGHUP, SIG_DFL);
        signal(SIGINT, SIG_DFL);
        signal(SIGQUIT, SIG_DFL);
        signal(SIGTERM, SIG_DFL);
        sigset_t empty;
        sigemptyset(&empty);
        sigprocmask(SIG_SETMASK, &empty, NULL);
        execl(path, name, (char *)NULL);
        _exit(127);
    }
    return pid;
}

// Watch the login shell too. A grandchild may keep the slave open.
int phantom_pty_watch(pid_t pid) {
    int queue = kqueue();
    struct kevent event;
    EV_SET(&event, pid, EVFILT_PROC, EV_ADD | EV_ONESHOT, NOTE_EXIT, 0, NULL);
    if (queue >= 0 && kevent(queue, &event, 1, NULL, 0, NULL) < 0) {
        close(queue);
        return -1;
    }
    return queue;
}

int phantom_pty_wait(int listener, int master, int watcher, int client,
                     int pending, int timeout) {
    struct pollfd watches[] = {
        {listener, POLLIN, 0}, {pending ? -1 : master, POLLIN, 0},
        {watcher, POLLIN, 0}, {client, POLLIN | (pending ? POLLOUT : 0), 0}
    };
    if (poll(watches, 4, timeout) < 0) return errno == EINTR ? 0 : -1;
    return (watches[0].revents ? 1 : 0) | (watches[1].revents ? 2 : 0) |
        (watches[2].revents ? 4 : 0) | (watches[3].revents & ~POLLOUT ? 8 : 0) |
        (watches[3].revents & POLLOUT ? 16 : 0);
}

void phantom_pty_finish(int master, pid_t pid) {
    // Only signal this terminal's foreground group and our unreaped child.
    // A process that has left the terminal is outside this session.
    pid_t group = tcgetpgrp(master);
    if (group > 1 && group != pid && group != getpgrp()) kill(-group, SIGHUP);
    if (waitpid(pid, NULL, WNOHANG) == pid) return;
    kill(pid, SIGHUP);
    for (int i = 0; i < 20; ++i) {
        if (waitpid(pid, NULL, WNOHANG) == pid) return;
        usleep(25000);
    }
    if (group > 1 && group != pid && group != getpgrp() && tcgetpgrp(master) == group)
        kill(-group, SIGKILL);
    kill(pid, SIGKILL);
    // Darwin can hold a dying session leader in exit until its master
    // closes. Return to Rust to drop that descriptor before we exit.
    waitpid(pid, NULL, WNOHANG);
}
