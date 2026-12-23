package tech.chaitalks.arthasastra.chart

import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.Pace
import tech.chaitalks.arthasastra.data.Trends

/** The app's charts. Each has a card on the Trends screen and its own widget. */
enum class ChartKind(val title: String, val empty: String) {
    PACE("Spending pace", "No spending yet this month or last."),
    MONTHS("Income and spending", "Months appear here once transactions have synced."),
    CATEGORIES("Against your usual", "Nothing stands out yet. This compares each category with your last three months."),
    NET_WORTH("Net worth", "One reading is saved each day; the line appears tomorrow.");

    fun hasData(t: Trends): Boolean = when (this) {
        PACE -> t.pace.any
        MONTHS -> t.months.isNotEmpty()
        CATEGORIES -> t.categories.isNotEmpty()
        NET_WORTH -> t.netWorth.size >= 2
    }

    /** The one number the chart leads with, if it has one. */
    fun headline(t: Trends, hide: Boolean): String? = when (this) {
        PACE -> t.pace.current.lastOrNull()?.let { amount(it, hide) }
        NET_WORTH -> t.netWorth.lastOrNull()?.let { amount(it.cents, hide) }
        else -> null
    }

    /** One line saying what the chart shows. */
    fun note(t: Trends, hide: Boolean): String = when (this) {
        PACE -> paceNote(t.pace, isCurrent = true, hide)
        MONTHS -> t.keptPerMonth.let { k ->
            when {
                k == null -> "An average shows once a full month has passed."
                k < 0 -> "Over by ${amount(-k, hide)} in an average month"
                else -> "You keep ${amount(k, hide)} in an average month"
            }
        }
        CATEGORIES -> "This month so far, against your 3-month average"
        NET_WORTH -> {
            val first = t.netWorth.first()
            val change = t.netWorth.last().cents - first.cents
            "${if (change < 0) "Down" else "Up"} ${amount(Math.abs(change), hide)} since ${Dates.short(first.date)}"
        }
    }

    companion object {
        fun amount(cents: Long, hide: Boolean): String = if (hide) Money.HIDDEN else Money.whole(cents)

        fun paceNote(p: Pace, isCurrent: Boolean, hide: Boolean): String {
            if (!p.comparable) return "Nothing in ${p.prevLabel} to compare with yet."
            val than = if (isCurrent) "than at this point in ${p.prevLabel}" else "than ${p.prevLabel}"
            return "${amount(Math.abs(p.diff), hide)} ${if (p.diff < 0) "less" else "more"} $than"
        }
    }
}
