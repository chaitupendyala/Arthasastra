package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money

private fun title(n: Long) = "$n new ${if (n == 1L) "transaction" else "transactions"}"

@Composable
fun UpdatesScreen() {
    val nav = LocalNav.current
    val c = LocalArtha.current
    val loader = rememberLoader(Unit) { it.digests() }
    Column(Modifier.fillMaxSize()) {
        Header("Updates")
        LoaderBox(loader) { data ->
            LazyColumn(Modifier.fillMaxSize()) {
                item {
                    Text(
                        "One update per sync that found new transactions. Next sync ${data.nextSync}.",
                        color = c.muted, fontSize = 14.sp, modifier = Modifier.padding(16.dp),
                    )
                }
                if (data.digests.isEmpty()) item { EmptyView("No updates yet.") }
                items(data.digests, key = { it.id }) { d ->
                    ListRow(onClick = { nav.open(Screen.Digest(d.id)) }) {
                        TwoLines(title(d.count), Dates.localTime(d.createdAt) + if (!d.pushed) " · not sent" else "")
                        Column(horizontalAlignment = Alignment.End) {
                            Text(Money.fmt(d.outCents), fontWeight = FontWeight.Bold, color = c.text)
                            if (d.inCents > 0) Text("+${Money.fmt(d.inCents)}", fontSize = 13.sp, color = c.pos)
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun DigestScreen(id: Long) {
    val nav = LocalNav.current
    val c = LocalArtha.current
    val loader = rememberLoader(id) { it.digest(id) }
    Column(Modifier.fillMaxSize()) {
        BackHeader(loader.data?.let { title(it.count) } ?: "Update", onBack = { nav.back() })
        LoaderBox(loader) { d ->
            LazyColumn(Modifier.fillMaxSize()) {
                item {
                    Column(Modifier.fillMaxWidth().padding(16.dp)) {
                        Text(Dates.localTime(d.createdAt), color = c.muted, fontSize = 14.sp)
                        Row {
                            Column(Modifier.weight(1f)) {
                                Text("Spent", color = c.muted, fontSize = 13.sp)
                                Text(Money.fmt(d.outCents), fontSize = 22.sp, fontWeight = FontWeight.ExtraBold, color = c.text)
                            }
                            Column(Modifier.weight(1f)) {
                                Text("Received", color = c.muted, fontSize = 13.sp)
                                Text(Money.fmt(d.inCents), fontSize = 22.sp, fontWeight = FontWeight.ExtraBold, color = c.pos)
                            }
                        }
                        d.pushError?.let { Text("Notification failed: $it", color = c.neg, fontSize = 13.sp) }
                    }
                }
                d.groups.forEachIndexed { gi, g ->
                    item(key = "g$gi") {
                        SectionTitle(g.account, "${Money.fmt(g.spent)} spent")
                    }
                    items(g.items) { t ->
                        val open = t.transactionId?.let { tid -> { nav.open(Screen.Txn(tid)) } }
                        ListRow(onClick = open) {
                            Dot(hexColor(t.color))
                            TwoLines(t.name, "${Dates.dayLabel(t.date)} · ${t.category}")
                            Column(horizontalAlignment = Alignment.End) {
                                Amount(t.amount)
                                if (t.pending) Tag("Pending")
                            }
                        }
                    }
                }
            }
        }
    }
}
