package tech.chaitalks.arthasastra.data

import java.text.NumberFormat
import java.time.Duration
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale

object Money {
    /** Shown in place of an amount while amounts are hidden. */
    const val HIDDEN = "***"

    /** `$1,234.56`, `-$12.00`. */
    fun fmt(cents: Long): String {
        val f = NumberFormat.getCurrencyInstance(Locale.US)
        val s = f.format(Math.abs(cents) / 100.0)
        return if (cents < 0) "-$s" else s
    }

    /** Rounded to whole dollars: `$12,346`. */
    fun whole(cents: Long): String {
        val f = NumberFormat.getCurrencyInstance(Locale.US).apply { maximumFractionDigits = 0; minimumFractionDigits = 0 }
        val s = f.format(Math.round(Math.abs(cents) / 100.0))
        return if (cents < 0) "-$s" else s
    }

    /** Plaid sign: money in gets a plus and is flagged so it can be shown green. */
    fun signed(cents: Long): Pair<String, Boolean> =
        if (cents < 0) "+${fmt(-cents)}" to true else fmt(cents) to false

    /** A budget's headline: `$120 left` or `$40 over`. */
    fun leftOrOver(left: Long): String = if (left < 0) "${whole(-left)} over" else "${whole(left)} left"

    /** For a limit field: `400` for whole dollars, `412.50` otherwise. */
    fun limit(cents: Long): String = if (cents % 100 == 0L) (cents / 100).toString() else plain(cents)

    /** For editing: `1250.00`. */
    fun plain(cents: Long): String {
        val abs = Math.abs(cents)
        return String.format(Locale.US, "%s%d.%02d", if (cents < 0) "-" else "", abs / 100, abs % 100)
    }
}

object Dates {
    private val monthDay = DateTimeFormatter.ofPattern("EEE, MMM d", Locale.US)
    private val monthDayYear = DateTimeFormatter.ofPattern("EEE, MMM d, yyyy", Locale.US)
    private val short = DateTimeFormatter.ofPattern("MMM d", Locale.US)
    private val time = DateTimeFormatter.ofPattern("MMM d, h:mm a", Locale.US)
    private val clock = DateTimeFormatter.ofPattern("h:mm a", Locale.US)

    private fun parse(date: String): LocalDate? = runCatching { LocalDate.parse(date.take(10)) }.getOrNull()

    fun dayLabel(date: String, today: LocalDate = LocalDate.now()): String {
        val d = parse(date) ?: return date
        return when {
            d == today -> "Today"
            d == today.minusDays(1) -> "Yesterday"
            d.year == today.year -> d.format(monthDay)
            else -> d.format(monthDayYear)
        }
    }

    fun short(date: String): String = parse(date)?.format(short) ?: date

    fun until(date: String, today: LocalDate = LocalDate.now()): String {
        val d = parse(date) ?: return ""
        return when (val n = ChronoUnit.DAYS.between(today, d)) {
            0L -> "today"
            1L -> "tomorrow"
            in 2..Long.MAX_VALUE -> "in $n days"
            -1L -> "yesterday"
            else -> "${-n} days ago"
        }
    }

    fun daysUntil(date: String, today: LocalDate = LocalDate.now()): Long =
        parse(date)?.let { ChronoUnit.DAYS.between(today, it) } ?: Long.MAX_VALUE

    private fun instant(rfc3339: String) = runCatching { OffsetDateTime.parse(rfc3339) }.getOrNull()

    fun localTime(rfc3339: String): String =
        instant(rfc3339)?.atZoneSameInstant(ZoneId.systemDefault())?.format(time) ?: rfc3339

    fun clock(rfc3339: String): String =
        instant(rfc3339)?.atZoneSameInstant(ZoneId.systemDefault())?.format(clock) ?: ""

    fun ago(rfc3339: String): String {
        val t = instant(rfc3339) ?: return rfc3339
        val mins = Duration.between(t.toInstant(), java.time.Instant.now()).toMinutes()
        return when {
            mins < 1 -> "just now"
            mins < 60 -> "$mins min ago"
            mins < 60 * 24 -> "${mins / 60} h ago"
            mins < 60 * 24 * 7 -> "${mins / (60 * 24)} d ago"
            else -> localTime(rfc3339)
        }
    }
}

fun parseColor(hex: String): Int = runCatching { android.graphics.Color.parseColor(hex) }.getOrDefault(0xFF9E9E9E.toInt())
