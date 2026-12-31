package terminal.emulator.runtime

import java.security.MessageDigest

/** 字符串的 SHA-256 十六进制摘要，全仓唯一实现。 */
internal fun sha256Hex(value: String): String = MessageDigest.getInstance("SHA-256")
    .digest(value.toByteArray(Charsets.UTF_8))
    .joinToString("") { byte -> "%02x".format(byte.toInt() and 0xFF) }
