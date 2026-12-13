#pragma once
#include <cerrno>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <sys/socket.h>

namespace rnmd {
inline int window(int fd) {
    int value = 0;
    socklen_t len = sizeof(value);
    return getsockopt(fd, IPPROTO_TCP, TCP_WINDOW_CLAMP, &value, &len) == 0 ? value : -errno;
}
inline int set_window(int fd, int bytes) {
    if (fd < 0 || bytes < 1024 || bytes > 1048576) return -EINVAL;
    if (setsockopt(fd, IPPROTO_TCP, TCP_WINDOW_CLAMP, &bytes, sizeof(bytes)) != 0) return -errno;
    return window(fd);
}
inline bool tcp_snapshot(int fd, tcp_info& info) {
    socklen_t len = sizeof(info);
    return getsockopt(fd, IPPROTO_TCP, TCP_INFO, &info, &len) == 0;
}
}
