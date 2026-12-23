package tech.chaitalks.arthasastra.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Server address, username and sign-in token. The token is encrypted with a key that
 * lives in the Android Keystore, so a copy of the app's files alone is useless.
 */
class Session(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences("session", Context.MODE_PRIVATE)

    /** Empty until the first-run setup has been completed. */
    var server: String
        get() = prefs.getString(KEY_SERVER, null) ?: ""
        set(value) {
            prefs.edit().putString(KEY_SERVER, normalizeServer(value)).apply()
        }

    var username: String
        get() = prefs.getString(KEY_USERNAME, null) ?: ""
        set(value) {
            prefs.edit().putString(KEY_USERNAME, value).apply()
        }

    var token: String?
        get() = prefs.getString(KEY_TOKEN, null)?.let { TokenCrypto.decrypt(it) }
        set(value) {
            val e = prefs.edit()
            if (value == null) e.remove(KEY_TOKEN) else e.putString(KEY_TOKEN, TokenCrypto.encrypt(value))
            e.apply()
        }

    /** Show *** in place of amounts, until tapped again. */
    var hideAmounts: Boolean
        get() = prefs.getBoolean(KEY_HIDE_AMOUNTS, false)
        set(value) {
            prefs.edit().putBoolean(KEY_HIDE_AMOUNTS, value).apply()
        }

    val signedIn: Boolean get() = token != null

    companion object {
        private const val KEY_SERVER = "server"
        private const val KEY_TOKEN = "token"
        private const val KEY_USERNAME = "username"
        private const val KEY_HIDE_AMOUNTS = "hide_amounts"

        fun normalizeServer(input: String): String {
            var s = input.trim().trimEnd('/')
            if (s.isNotEmpty() && !s.startsWith("http://") && !s.startsWith("https://")) s = "https://$s"
            return s
        }
    }
}

private object TokenCrypto {
    private const val ALIAS = "arthasastra_token_key"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        return gen.generateKey()
    }

    fun encrypt(plain: String): String {
        val c = Cipher.getInstance(TRANSFORMATION)
        c.init(Cipher.ENCRYPT_MODE, key())
        val out = c.iv + c.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(out, Base64.NO_WRAP)
    }

    fun decrypt(stored: String): String? = try {
        val bytes = Base64.decode(stored, Base64.NO_WRAP)
        val c = Cipher.getInstance(TRANSFORMATION)
        c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes.copyOfRange(0, 12)))
        String(c.doFinal(bytes.copyOfRange(12, bytes.size)), Charsets.UTF_8)
    } catch (e: Exception) {
        null
    }
}
