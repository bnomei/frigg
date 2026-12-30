package androidx.room3

import androidx.sqlite.SQLiteStatement

abstract class RoomDatabase {
    val invalidationTracker: InvalidationTracker
    fun close()
    abstract suspend fun clearAllTables()
}

interface PooledConnection {
    suspend fun <R> usePrepared(sql: String, block: suspend (SQLiteStatement) -> R): R
}

interface TransactionScope<T> : PooledConnection {
    suspend fun <R> withNestedTransaction(block: suspend TransactionScope<R>.() -> R): R
    suspend fun rollback(result: T): Nothing
}

suspend fun <R> RoomDatabase.withReadTransaction(block: suspend TransactionScope<R>.() -> R): R
suspend fun <R> RoomDatabase.withWriteTransaction(block: suspend TransactionScope<R>.() -> R): R
