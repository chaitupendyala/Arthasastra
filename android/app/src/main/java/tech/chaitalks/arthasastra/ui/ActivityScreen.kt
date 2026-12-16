package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.Txn
import tech.chaitalks.arthasastra.data.TxnFilter

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ActivityScreen(initial: TxnFilter) {
    val model = LocalModel.current
    val nav = LocalNav.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()

    var scopeFilter by remember(initial) { mutableStateOf(initial.copy(q = "")) }
    var query by remember(initial) { mutableStateOf(initial.q) }
    var debounced by remember(initial) { mutableStateOf(initial.q) }
    val items = remember(initial) { mutableStateListOf<Txn>() }
    var total by remember(initial) { mutableStateOf<Long?>(null) }
    var page by remember(initial) { mutableIntStateOf(0) }
    var hasMore by remember(initial) { mutableStateOf(false) }
    var loading by remember(initial) { mutableStateOf(false) }
    var error by remember(initial) { mutableStateOf<String?>(null) }
    var generation by remember(initial) { mutableIntStateOf(0) }

    val filter = scopeFilter.copy(q = debounced)

    fun load(reset: Boolean) {
        val gen = generation
        val next = if (reset) 0 else page + 1
        loading = true
        error = null
        scope.launch {
            try {
                val p = model.api.transactions(filter, next)
                if (gen != generation) return@launch
                if (reset) items.clear()
                // A sync between pages can shift rows; never show one twice.
                val seen = items.mapTo(HashSet()) { it.id }
                items.addAll(p.items.filter { it.id !in seen })
                total = p.total
                page = next
                hasMore = p.hasMore
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (gen == generation) error = model.messageFor(e)
            } finally {
                if (gen == generation) loading = false
            }
        }
    }

    LaunchedEffect(query) {
        delay(350)
        debounced = query
    }
    LaunchedEffect(debounced, scopeFilter) {
        generation++
        load(reset = true)
    }

    Column(Modifier.fillMaxSize()) {
        if (initial.hasScope) BackHeader("Activity", onBack = { nav.back() }) else Header("Activity") {
            total?.let { Text("$it", color = c.muted, fontSize = 15.sp) }
        }
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            placeholder = { Text("Search name, merchant or note") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        )
        if (scopeFilter.hasScope) {
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(scopeLabel(scopeFilter), color = c.muted, fontSize = 14.sp, modifier = Modifier.weight(1f))
                TextButton(onClick = { scopeFilter = TxnFilter() }) { Text("Clear") }
            }
        }
        PullToRefreshBox(
            isRefreshing = loading && items.isNotEmpty() && page == 0,
            onRefresh = { generation++; load(reset = true) },
            modifier = Modifier.fillMaxSize(),
        ) {
            when {
                items.isEmpty() && error != null -> ErrorView(error!!) { generation++; load(reset = true) }
                items.isEmpty() && loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                items.isEmpty() -> Centered { Text("No transactions match.", color = c.muted) }
                else -> TxnList(items, hasMore, loading, error) { load(reset = false) }
            }
        }
    }
}

private fun scopeLabel(f: TxnFilter): String = buildList {
    f.categoryLabel?.let { add(it) }
    f.accountLabel?.let { add(it) }
    if (f.from != null && f.to != null) add("${Dates.short(f.from)} – ${Dates.short(f.to)}")
}.joinToString(" · ").ifEmpty { "Filtered" }

@Composable
private fun TxnList(items: List<Txn>, hasMore: Boolean, loading: Boolean, error: String?, loadMore: () -> Unit) {
    val nav = LocalNav.current
    val c = LocalArtha.current
    val groups = items.groupBy { it.date }
    LazyColumn(Modifier.fillMaxSize()) {
        groups.forEach { (date, rows) ->
            item(key = "d$date") {
                val spent = rows.filter { it.kind == "expense" && !it.hidden }.sumOf { it.amount }
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp)) {
                    Text(Dates.dayLabel(date), fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, color = c.text, modifier = Modifier.weight(1f))
                    if (spent > 0) Text("${Money.fmt(spent)} spent", fontSize = 13.sp, color = c.muted)
                }
            }
            items(rows, key = { "t${it.id}" }) { t -> TxnRow(t) { nav.open(Screen.Txn(t.id)) } }
        }
        if (hasMore || error != null) {
            item(key = "more") {
                if (error != null) {
                    TextButton(onClick = loadMore, modifier = Modifier.padding(16.dp)) { Text("Couldn't load more. Try again") }
                } else {
                    LaunchedEffect(items.size) { if (!loading) loadMore() }
                    Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                }
            }
        }
    }
}

@Composable
fun TxnRow(t: Txn, onClick: () -> Unit) {
    ListRow(onClick = onClick) {
        Dot(hexColor(t.color))
        val sub = buildString {
            append(t.category)
            append(" · ")
            append(t.account)
            if (!t.note.isNullOrBlank()) append("\n").append(t.note)
        }
        TwoLines(t.name, sub, dim = t.hidden)
        Column(horizontalAlignment = Alignment.End) {
            Amount(t.amount)
            t.myShare?.let { Text("Your share ${Money.fmt(it)}", fontSize = 12.sp, color = LocalArtha.current.muted) }
            if (t.pending) Tag("Pending")
            if (t.hidden) Tag("Hidden")
        }
    }
}
