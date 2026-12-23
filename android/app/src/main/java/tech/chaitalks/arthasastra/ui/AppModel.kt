package tech.chaitalks.arthasastra.ui

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import tech.chaitalks.arthasastra.data.Api
import tech.chaitalks.arthasastra.data.ApiException
import tech.chaitalks.arthasastra.data.Session
import tech.chaitalks.arthasastra.widget.Widgets

/** App-wide state: the session, the API client and whether we're signed in. */
class AppModel(context: Context) {
    private val appContext = context.applicationContext
    val session = Session(appContext)
    val api = Api(session)
    var signedIn by mutableStateOf(session.signedIn)
        private set

    /** While true, Home, Accounts, Budgets and the totals widgets show *** for amounts. */
    var amountsHidden by mutableStateOf(session.hideAmounts)
        private set

    fun toggleAmounts() {
        amountsHidden = !amountsHidden
        session.hideAmounts = amountsHidden
        Widgets.refresh(appContext)
    }

    fun onSignedIn(server: String, signIn: tech.chaitalks.arthasastra.data.SignIn) {
        session.server = server
        session.username = signIn.username
        session.token = signIn.token
        signedIn = true
        Widgets.refresh(appContext)
    }

    fun signOut() {
        session.token = null
        signedIn = false
        Widgets.refresh(appContext)
    }

    /** Call after any change so home-screen widgets show it. */
    fun changed() = Widgets.refresh(appContext)

    /** A user-facing message for a failed call; a 401 signs out. */
    fun messageFor(e: Exception): String {
        if (e is ApiException && e.code == 401) signOut()
        return e.message ?: "Something went wrong."
    }
}

val LocalModel = staticCompositionLocalOf<AppModel> { error("AppModel not provided") }

/** Loads data for a screen and keeps it, its error and a refreshing flag. */
class Loader<T>(private val model: AppModel, private val scope: CoroutineScope, private val block: suspend () -> T) {
    var data by mutableStateOf<T?>(null)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var loading by mutableStateOf(false)
        private set

    fun refresh() {
        scope.launch {
            loading = true
            error = null
            try {
                data = block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = model.messageFor(e)
            } finally {
                loading = false
            }
        }
    }
}

@Composable
fun <T> rememberLoader(vararg keys: Any?, block: suspend (Api) -> T): Loader<T> {
    val model = LocalModel.current
    val scope = rememberCoroutineScope()
    val loader = remember(*keys) { Loader(model, scope) { block(model.api) } }
    LaunchedEffect(loader) { loader.refresh() }
    return loader
}
