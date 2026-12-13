#include <jni.h>
#include "socket_core.h"

extern "C" JNIEXPORT jint JNICALL
Java_com_rnmd_tgu_dpi_NativeDpiCore_setWindow(JNIEnv*, jobject, jint fd, jint bytes) {
    return rnmd::set_window(fd, bytes);
}

extern "C" JNIEXPORT jintArray JNICALL
Java_com_rnmd_tgu_dpi_NativeDpiCore_snapshot(JNIEnv* env, jobject, jint fd) {
    tcp_info info{};
    if (!rnmd::tcp_snapshot(fd, info)) return env->NewIntArray(0);
    const jint data[] = {
        static_cast<jint>(info.tcpi_state), static_cast<jint>(info.tcpi_rtt),
        static_cast<jint>(info.tcpi_total_retrans), static_cast<jint>(info.tcpi_snd_mss),
        static_cast<jint>(info.tcpi_rcv_space), static_cast<jint>(info.tcpi_rcv_ssthresh),
        rnmd::window(fd)
    };
    jintArray result = env->NewIntArray(7);
    if (result != nullptr) env->SetIntArrayRegion(result, 0, 7, data);
    return result;
}
