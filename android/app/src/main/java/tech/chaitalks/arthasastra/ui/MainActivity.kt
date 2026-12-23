package tech.chaitalks.arthasastra.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import tech.chaitalks.arthasastra.BuildConfig
import tech.chaitalks.arthasastra.R
import tech.chaitalks.arthasastra.data.TxnFilter

/** Every place in the app. Tabs sit at the root; the rest are pushed on top. */
sealed interface Screen {
    data object Home : Screen
    data class Activity(val filter: TxnFilter = TxnFilter()) : Screen
    data object Accounts : Screen
    data object Updates : Screen
    data object Settings : Screen
    data object Budgets : Screen
    data object Trends : Screen
    data object WidgetPreview : Screen
    data class Txn(val id: Long) : Screen
    data class Split(val id: Long) : Screen
    data class AccountDetail(val id: Long) : Screen
    data class Digest(val id: Long) : Screen
}

private enum class Tab(val label: String, val icon: Int, val root: Screen) {
    Home("Home", R.drawable.ic_home, Screen.Home),
    Activity("Activity", R.drawable.ic_activity, Screen.Activity()),
    Accounts("Accounts", R.drawable.ic_accounts, Screen.Accounts),
    Updates("Updates", R.drawable.ic_updates, Screen.Updates),
    Settings("Settings", R.drawable.ic_settings, Screen.Settings),
}

/** Navigation for screens: open a screen on top, or go back. */
class Navigator(private val stack: MutableList<Screen>) {
    fun open(s: Screen) {
        stack.add(s)
    }

    fun back() {
        if (stack.size > 1) stack.removeAt(stack.lastIndex)
    }

    fun root(s: Screen) {
        stack.clear()
        stack.add(s)
    }
}

val LocalNav = staticCompositionLocalOf<Navigator> { error("Navigator not provided") }
val LocalSnackbar = staticCompositionLocalOf<SnackbarHostState> { error("Snackbar not provided") }

class MainActivity : ComponentActivity() {
    private var link by mutableStateOf<Uri?>(null)
    private var auto by mutableStateOf<AutoSignIn?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        handle(intent)
        val model = AppModel(this)
        setContent {
            ArthaTheme {
                CompositionLocalProvider(LocalModel provides model) {
                    if (model.signedIn) {
                        MainApp(link) { link = null }
                    } else {
                        SetupScreen(auto)
                    }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent?) {
        link = intent?.data
        // Debug builds only: the README screenshot script signs in with extras.
        if (BuildConfig.DEBUG && intent != null) {
            val server = intent.getStringExtra("server")
            val user = intent.getStringExtra("username")
            val pass = intent.getStringExtra("password")
            if (server != null && user != null && pass != null) auto = AutoSignIn(server, user, pass)
        }
    }

    override fun onStart() {
        super.onStart()
        tech.chaitalks.arthasastra.widget.Widgets.refresh(this)
    }
}

/**
 * Turns a link into a screen: notification links (`arthasastra://open/digests/12`)
 * and widget taps use the same paths as the website.
 */
private fun screenFor(uri: Uri): Screen? {
    val parts = uri.pathSegments
    return when {
        parts.isEmpty() || parts[0] == "home" -> Screen.Home
        parts[0] == "accounts" && parts.size >= 2 -> parts[1].toLongOrNull()?.let { Screen.AccountDetail(it) }
        parts[0] == "accounts" -> Screen.Accounts
        parts[0] == "settings" || parts[0] == "connections" -> Screen.Settings
        parts[0] == "budgets" -> Screen.Budgets
        parts[0] == "trends" -> Screen.Trends
        parts[0] == "widget-preview" && BuildConfig.DEBUG -> Screen.WidgetPreview
        parts.size >= 2 && parts[0] == "digests" -> parts[1].toLongOrNull()?.let { Screen.Digest(it) }
        parts.size == 1 && parts[0] == "digests" -> Screen.Updates
        parts.size >= 3 && parts[0] == "transactions" && parts[2] == "split" -> parts[1].toLongOrNull()?.let { Screen.Split(it) }
        parts.size >= 2 && parts[0] == "transactions" -> parts[1].toLongOrNull()?.let { Screen.Txn(it) }
        parts.size == 1 && parts[0] == "transactions" -> Screen.Activity()
        else -> null
    }
}

@Composable
private fun MainApp(link: Uri?, onLinkHandled: () -> Unit) {
    val stack = remember { mutableStateListOf<Screen>(Screen.Home) }
    val nav = remember { Navigator(stack) }
    val snackbar = remember { SnackbarHostState() }
    val c = LocalArtha.current

    LaunchedEffect(link) {
        val target = link?.let(::screenFor)
        if (target != null) {
            val tab = Tab.entries.firstOrNull { it.root == target }
            if (tab != null) nav.root(target) else {
                nav.root(
                    when (target) {
                        is Screen.Digest -> Screen.Updates
                        is Screen.AccountDetail -> Screen.Accounts
                        is Screen.Budgets, is Screen.Trends, is Screen.WidgetPreview -> Screen.Home
                        else -> Screen.Activity()
                    },
                )
                nav.open(target)
            }
        }
        if (link != null) onLinkHandled()
    }

    BackHandler(enabled = stack.size > 1) { nav.back() }

    val current = stack.last()
    val rootTab = Tab.entries.firstOrNull { tab ->
        val root = stack.first()
        if (tab == Tab.Activity) root is Screen.Activity else tab.root == root
    } ?: Tab.Home

    CompositionLocalProvider(LocalNav provides nav, LocalSnackbar provides snackbar) {
        Scaffold(
            containerColor = c.bg,
            snackbarHost = { SnackbarHost(snackbar) },
            bottomBar = {
                Column {
                    HorizontalDivider(color = c.line)
                    NavigationBar(containerColor = c.bg) {
                        Tab.entries.forEach { tab ->
                            NavigationBarItem(
                                selected = tab == rootTab,
                                onClick = { nav.root(tab.root) },
                                icon = { Icon(painterResource(tab.icon), contentDescription = tab.label) },
                                label = { Text(tab.label, maxLines = 1, overflow = TextOverflow.Clip) },
                                colors = NavigationBarItemDefaults.colors(
                                    selectedIconColor = c.text,
                                    selectedTextColor = c.text,
                                    unselectedIconColor = c.muted,
                                    unselectedTextColor = c.muted,
                                    indicatorColor = c.track,
                                ),
                            )
                        }
                    }
                }
            },
        ) { padding ->
            Box(Modifier.fillMaxSize().padding(padding)) {
                when (val s = current) {
                    Screen.Home -> HomeScreen()
                    is Screen.Activity -> ActivityScreen(s.filter)
                    Screen.Accounts -> AccountsScreen()
                    Screen.Updates -> UpdatesScreen()
                    Screen.Settings -> SettingsScreen()
                    Screen.Budgets -> BudgetsScreen()
                    Screen.Trends -> TrendsScreen()
                    Screen.WidgetPreview -> WidgetPreviewScreen()
                    is Screen.Txn -> TransactionScreen(s.id)
                    is Screen.Split -> SplitScreen(s.id)
                    is Screen.AccountDetail -> AccountScreen(s.id)
                    is Screen.Digest -> DigestScreen(s.id)
                }
            }
        }
    }
}
