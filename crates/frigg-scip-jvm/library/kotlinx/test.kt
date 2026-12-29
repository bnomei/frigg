package kotlinx.coroutines.test

import kotlin.coroutines.*
import kotlin.time.Duration
import kotlinx.coroutines.*

interface TestScope : CoroutineScope { val testScheduler: TestCoroutineScheduler; val backgroundScope: CoroutineScope }
class TestCoroutineScheduler : AbstractCoroutineContextElement(), CoroutineContext.Element {
    val currentTime: Long
    val timeSource: kotlin.time.TimeSource.WithComparableMarks
    fun advanceUntilIdle()
    fun runCurrent()
    fun advanceTimeBy(delayTimeMillis: Long)
    fun advanceTimeBy(delayTime: Duration)
    companion object Key : CoroutineContext.Key<TestCoroutineScheduler>
}
abstract class TestDispatcher : CoroutineDispatcher() { abstract val scheduler: TestCoroutineScheduler }
class TestResult
fun TestScope(context: CoroutineContext = EmptyCoroutineContext): TestScope
fun StandardTestDispatcher(scheduler: TestCoroutineScheduler? = null, name: String? = null): TestDispatcher
fun UnconfinedTestDispatcher(scheduler: TestCoroutineScheduler? = null, name: String? = null): TestDispatcher
fun runTest(context: CoroutineContext = EmptyCoroutineContext, timeout: Duration = 0, testBody: suspend TestScope.() -> Unit): TestResult
fun runTest(context: CoroutineContext = EmptyCoroutineContext, dispatchTimeoutMs: Long, testBody: suspend TestScope.() -> Unit): TestResult
fun TestScope.runTest(timeout: Duration = 0, testBody: suspend TestScope.() -> Unit): TestResult
fun TestScope.runTest(dispatchTimeoutMs: Long, testBody: suspend TestScope.() -> Unit): TestResult
fun TestScope.advanceUntilIdle()
fun TestScope.runCurrent()
fun TestScope.advanceTimeBy(delayTimeMillis: Long)
fun TestScope.advanceTimeBy(delayTime: Duration)
val TestScope.currentTime: Long
val TestScope.testTimeSource: kotlin.time.TimeSource.WithComparableMarks
fun Dispatchers.setMain(dispatcher: CoroutineDispatcher)
fun Dispatchers.resetMain()
