package com.musiccli.android.accounts

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal enum class AccountProvider(val label: String) {
    YouTube("YouTube Music"), Yandex("Яндекс Музыка"), Vk("VK Музыка"),
}

internal interface AccountStorage {
    fun read(key: String): String?
    fun write(key: String, value: String?)
}

internal interface AccountCrypto {
    fun encrypt(key: String, plaintext: ByteArray): ByteArray
    fun decrypt(key: String, ciphertext: ByteArray): ByteArray
}

internal class SecureAccountStore(private val storage: AccountStorage, private val crypto: AccountCrypto) {
    fun save(provider: AccountProvider, credential: String) {
        require(credential.isNotBlank())
        val key = provider.name
        storage.write(key, Base64.getEncoder().encodeToString(crypto.encrypt(key, credential.toByteArray())))
    }

    fun credential(provider: AccountProvider): String? {
        val key = provider.name
        val encrypted = storage.read(key) ?: return null
        return runCatching { crypto.decrypt(key, Base64.getDecoder().decode(encrypted)).decodeToString() }.getOrNull()
    }

    fun logout(provider: AccountProvider) = storage.write(provider.name, null)

    companion object {
        @Volatile private var instance: SecureAccountStore? = null

        fun get(context: Context): SecureAccountStore = instance ?: synchronized(this) {
            instance ?: create(context.applicationContext).also { instance = it }
        }

        private fun create(context: Context): SecureAccountStore {
            val prefs = context.getSharedPreferences("encrypted_accounts_v1", Context.MODE_PRIVATE)
            return SecureAccountStore(object : AccountStorage {
                override fun read(key: String) = prefs.getString(key, null)
                override fun write(key: String, value: String?) {
                    val edit = prefs.edit()
                    if (value == null) edit.remove(key) else edit.putString(key, value)
                    check(edit.commit()) { "Не удалось обновить хранилище аккаунтов." }
                }
            }, AesGcmAccountCrypto(::keystoreKey))
        }

        private fun keystoreKey(): SecretKey {
            val alias = "com.musiccli.android.accounts.v1"
            val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            return store.getKey(alias, null) as? SecretKey ?: KeyGenerator
                .getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
                .apply {
                    init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .build())
                }
                .generateKey()
        }
    }
}

internal class AesGcmAccountCrypto(private val loadKey: () -> SecretKey) : AccountCrypto {
    private val secret by lazy(loadKey)

    override fun encrypt(key: String, plaintext: ByteArray): ByteArray =
        Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.ENCRYPT_MODE, secret)
            updateAAD(key.toByteArray())
            iv + doFinal(plaintext)
        }

    override fun decrypt(key: String, ciphertext: ByteArray): ByteArray =
        Cipher.getInstance("AES/GCM/NoPadding").run {
            require(ciphertext.size >= IV_BYTES + 16)
            init(Cipher.DECRYPT_MODE, secret, GCMParameterSpec(128, ciphertext.copyOfRange(0, IV_BYTES)))
            updateAAD(key.toByteArray())
            doFinal(ciphertext, IV_BYTES, ciphertext.size - IV_BYTES)
        }

    private companion object { const val IV_BYTES = 12 }
}
