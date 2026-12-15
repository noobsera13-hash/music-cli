package com.musiccli.android

import com.musiccli.android.accounts.AccountProvider
import com.musiccli.android.accounts.AccountStorage
import com.musiccli.android.accounts.AesGcmAccountCrypto
import com.musiccli.android.accounts.SecureAccountStore
import java.util.Base64
import javax.crypto.spec.SecretKeySpec
import org.junit.Assert.*
import org.junit.Test

class SecureAccountStoreTest {
    private class Storage : AccountStorage {
        val map = mutableMapOf<String, String>()
        override fun read(key: String) = map[key]
        override fun write(key: String, value: String?) {
            if (value == null) map.remove(key) else map[key] = value
        }
    }
    private val key = SecretKeySpec(ByteArray(32) { it.toByte() }, "AES")
    private val storage = Storage()
    private val store = SecureAccountStore(storage, AesGcmAccountCrypto { key })

    @Test fun roundTripsAllProvidersWithFreshNonces() {
        for (provider in AccountProvider.entries) {
            val secret = "sample токен $provider"
            store.save(provider, secret)
            val first = storage.read(provider.name)
            assertNotNull(first)
            assertFalse(first.orEmpty().contains(secret))
            store.save(provider, secret)
            assertNotEquals(first, storage.read(provider.name))
            val restarted = SecureAccountStore(storage, AesGcmAccountCrypto { key })
            assertEquals(secret, restarted.credential(provider))
        }
    }

    @Test fun logoutRemovesOnlyThatProvidersCiphertext() {
        store.save(AccountProvider.YouTube, "cookie")
        store.save(AccountProvider.Yandex, "token")
        store.logout(AccountProvider.YouTube)
        store.logout(AccountProvider.YouTube)
        assertNull(storage.read(AccountProvider.YouTube.name))
        assertNull(store.credential(AccountProvider.YouTube))
        assertEquals("token", store.credential(AccountProvider.Yandex))
    }

    @Test fun rejectsTamperingAndCrossProviderSwap() {
        store.save(AccountProvider.Vk, "token")
        val ciphertext = storage.read(AccountProvider.Vk.name)
        storage.write(AccountProvider.YouTube.name, ciphertext)
        assertNull(store.credential(AccountProvider.YouTube))
        val bytes = Base64.getDecoder().decode(ciphertext)
        bytes[bytes.lastIndex] = (bytes.last().toInt() xor 1).toByte()
        storage.write(AccountProvider.Vk.name, Base64.getEncoder().encodeToString(bytes))
        assertNull(store.credential(AccountProvider.Vk))
        storage.write(AccountProvider.Vk.name, "not base64**")
        assertNull(store.credential(AccountProvider.Vk))
    }
}
