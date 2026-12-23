package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.Summary
import tech.chaitalks.arthasastra.data.TxnFilter
import java.time.YearMonth

@Composable
fun HomeScreen() {
    var month by remember { mutableStateOf<String?>(null) }
    val loader = rememberLoader(month) { it.summary(month) }
    Column(Modifier.fillMaxSize()) {
        Header("Home") {
            loader.data?.let {
                Text(
                    masked(Money.whole(it.netWorth.total)), fontSize = 17.sp, fontWeight = FontWeight.Bold,
                    color = signColor(it.netWorth.total),
                    modifier = Modifier.togglesAmounts().padding(vertical = 8.dp),
                )
            }
        }
        LoaderBox(loader) { s ->
            HomeContent(s, onMonth = { month = it })
        }
    }
}

@Composable
private fun HomeContent(s: Summary, onMonth: (String?) -> Unit) {
    val c = LocalArtha.current
    val nav = LocalNav.current
    val ym = YearMonth.parse(s.month)
    val monthScope = TxnFilter(from = ym.atDay(1).toString(), to = ym.atEndOfMonth().toString())

    LazyColumn(Modifier.fillMaxSize()) {
        if (s.needsRelogin.isNotEmpty()) {
            item {
                Banner("${s.needsRelogin.joinToString(", ")} needs you to sign in again. Fix it under Connections on the website.")
            }
        }
        item {
            Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = { onMonth(s.prevMonth) }) { Text("‹", fontSize = 22.sp, color = c.text) }
                Text(s.monthLabel, fontSize = 17.sp, fontWeight = FontWeight.Bold, color = c.text, modifier = Modifier.weight(1f), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                TextButton(
                    onClick = { onMonth(if (ym.plusMonths(1) >= YearMonth.now()) null else ym.plusMonths(1).toString()) },
                    enabled = !s.isCurrentMonth,
                ) { Text("›", fontSize = 22.sp, color = if (s.isCurrentMonth) c.track else c.text) }
            }
        }
        item {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Stat("Spent", Money.fmt(s.spent), c.text, Modifier.weight(1f))
                Stat("Income", Money.fmt(s.income), c.pos, Modifier.weight(1f))
                Stat("Left", Money.fmt(s.left), signColor(s.left), Modifier.weight(1f))
            }
            if (s.prevSpent != 0L) {
                Text(
                    "${masked(Money.fmt(s.prevSpent))} spent in ${YearMonth.parse(s.prevMonth).month.getDisplayName(java.time.format.TextStyle.FULL, java.util.Locale.US)}.",
                    color = c.muted, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
        }

        s.pace?.takeIf { it.any }?.let { p ->
            item { SectionTitle("Spending pace", null) }
            item { PaceCard(p, s.isCurrentMonth) }
            item {
                TextButton(onClick = { nav.open(Screen.Trends) }, modifier = Modifier.padding(horizontal = 4.dp)) {
                    Text("All trends", color = c.accent)
                }
            }
        }

        s.budgets?.let { b ->
            item { SectionTitle("Budgets", if (b.any) masked(Money.leftOrOver(b.totalLeft)) else null) }
            if (!b.any) {
                item {
                    ListRow(onClick = { nav.open(Screen.Budgets) }) {
                        TwoLines("Set monthly limits", "See what's left in each category, and whether you're spending faster than the month allows.")
                        Tag("Set up", c.accent)
                    }
                }
            } else {
                item { BudgetTotal(b) }
                items(b.items, key = { "bud${it.categoryId}" }) { line ->
                    BudgetRow(line) { nav.open(Screen.Activity(monthScope.copy(categoryId = line.categoryId, categoryLabel = line.name))) }
                }
                item {
                    TextButton(onClick = { nav.open(Screen.Budgets) }, modifier = Modifier.padding(horizontal = 4.dp)) {
                        Text("Edit budgets", color = c.accent)
                    }
                }
            }
        }

        item { SectionTitle("Spending", masked(Money.fmt(s.spent))) }
        if (s.categories.isEmpty()) item { EmptyView("No spending this month yet.") }
        val max = s.categories.maxOfOrNull { it.cents }?.coerceAtLeast(1) ?: 1
        items(s.categories, key = { "cat${it.id}" }) { cat ->
            val share = if (s.spent > 0 && cat.cents > 0) " · ${Math.round(cat.cents * 100.0 / s.spent)}%" else ""
            Column(
                Modifier
                    .fillMaxWidth()
                    .clickable { nav.open(Screen.Activity(monthScope.copy(categoryId = cat.id, categoryLabel = cat.name))) }
                    .padding(horizontal = 16.dp, vertical = 10.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Dot(hexColor(cat.color))
                    Text(cat.name, fontSize = 15.sp, color = c.text, modifier = Modifier.weight(1f).padding(start = 10.dp))
                    Text(masked(Money.fmt(cat.cents)), fontSize = 15.sp, fontWeight = FontWeight.Bold, color = c.text)
                    Text(share, fontSize = 13.sp, color = c.muted)
                }
                Spacer(Modifier.height(6.dp))
                Bar(cat.cents.toFloat() / max, hexColor(cat.color))
            }
        }

        item { SectionTitle("Coming up", "${masked(Money.fmt(s.recurringMonthly))}/mo") }
        if (s.recurring.isEmpty()) item { EmptyView("No recurring bills found yet.") }
        items(s.recurring.sortedBy { it.nextDate }) { r ->
            val soon = Dates.daysUntil(r.nextDate) <= 7
            ListRow {
                TwoLines(r.name, "${r.frequency} · ${Dates.short(r.nextDate)} (${Dates.until(r.nextDate)})")
                Text(masked(Money.fmt(r.typicalCents)), fontWeight = FontWeight.Bold, color = if (soon) c.warn else c.text)
            }
        }

        item { SectionTitle("Paychecks", s.nextPayDate?.let { "Next around ${Dates.short(it)}" }) }
        if (s.paychecks.isEmpty()) item { EmptyView("No paychecks found yet.") }
        items(s.paychecks) { p ->
            ListRow {
                TwoLines(p.name, "${Dates.dayLabel(p.date)} · ${p.account}")
                Text(masked("+${Money.fmt(p.cents)}"), fontWeight = FontWeight.Bold, color = c.pos)
            }
        }

        item {
            Text(
                "Synced ${s.lastSyncAt?.let { Dates.ago(it) } ?: "never"} · next ${s.nextSync}",
                color = c.muted, fontSize = 13.sp, modifier = Modifier.padding(16.dp),
            )
        }
    }
}

@Composable
private fun Stat(label: String, value: String, color: Color, modifier: Modifier) {
    val c = LocalArtha.current
    Column(modifier.togglesAmounts().padding(vertical = 8.dp)) {
        Text(label, fontSize = 13.sp, color = c.muted)
        Text(masked(value), fontSize = 19.sp, fontWeight = FontWeight.ExtraBold, color = color, maxLines = 1)
    }
}
