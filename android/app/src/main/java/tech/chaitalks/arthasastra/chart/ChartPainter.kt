package tech.chaitalks.arthasastra.chart

import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Typeface
import android.text.TextPaint
import android.text.TextUtils
import tech.chaitalks.arthasastra.data.CategoryChange
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.MonthFlow
import tech.chaitalks.arthasastra.data.NetWorthPoint
import tech.chaitalks.arthasastra.data.Pace
import tech.chaitalks.arthasastra.data.Trends
import java.time.LocalDate
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

/** Colours as ARGB ints: the app passes its theme, widgets their dark one. */
data class ChartColors(
    val bg: Int, val text: Int, val muted: Int, val grid: Int, val base: Int,
    val accent: Int, val pos: Int, val neg: Int,
)

/**
 * Draws the charts on a plain Android canvas, so the app's screens and the
 * home-screen widgets (which can only show a picture) look the same.
 * [d] is pixels per dp; [w] and [h] are in pixels.
 */
class ChartPainter(private val canvas: Canvas, private val w: Float, private val h: Float, private val d: Float, private val c: ChartColors, private val hide: Boolean) {
    private val label = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textSize = 11 * d; color = c.muted }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeJoin = Paint.Join.ROUND; strokeCap = Paint.Cap.ROUND }

    fun draw(kind: ChartKind, t: Trends) = when (kind) {
        ChartKind.PACE -> pace(t.pace)
        ChartKind.MONTHS -> months(t.months)
        ChartKind.CATEGORIES -> categories(t.categories)
        ChartKind.NET_WORTH -> netWorth(t.netWorth)
    }

    // ------------------------------------------------------------ frame

    private class Scale(val lo: Double, val hi: Double, val step: Double)

    /** Round steps covering [lo]..[hi] in about [n] intervals. */
    private fun scale(lo: Double, hi0: Double, n: Int): Scale {
        val hi = if (hi0 <= lo) lo + 100 else hi0
        val raw = (hi - lo) / n
        val mag = 10.0.pow(floor(log10(raw)))
        val step = listOf(1.0, 2.0, 2.5, 5.0, 10.0).map { it * mag }.first { it >= raw * 0.999 }
        return Scale(floor(lo / step) * step, ceil(hi / step) * step, step)
    }

    private fun short(cents: Double): String {
        val dollars = abs(cents) / 100
        val s = if (cents < 0) "-$" else "$"
        fun trim(v: Double, decimals: Int) = String.format(Locale.US, "%.${decimals}f", v).trimEnd('0').trimEnd('.')
        return when {
            dollars >= 1e6 -> s + trim(dollars / 1e6, 2) + "M"
            dollars >= 1000 -> s + trim(dollars / 1000, 1) + "k"
            else -> s + Math.round(dollars)
        }
    }

    private inner class Frame(lo: Long, hi: Long, val top: Float) {
        val bottom = h - 18 * d
        private val s = scale(lo.toDouble(), hi.toDouble(), ((bottom - top) / (38 * d)).toInt().coerceIn(2, 4))
        private val ticks = generateSequence(s.lo) { it + s.step }.takeWhile { it <= s.hi + s.step / 2 }.toList()
        val left = if (hide) 4 * d else ticks.maxOf { label.measureText(short(it)) } + 8 * d
        val right = w - 6 * d

        fun y(v: Long): Float = top + ((s.hi - v) / (s.hi - s.lo) * (bottom - top)).toFloat()

        init {
            stroke.pathEffect = null
            stroke.strokeWidth = max(1f, d * 0.75f)
            label.textAlign = Paint.Align.RIGHT
            ticks.forEach { t ->
                val y = top + ((s.hi - t) / (s.hi - s.lo) * (bottom - top)).toFloat()
                stroke.color = if (abs(t) < 0.5) c.base else c.grid
                canvas.drawLine(left, y, right, y, stroke)
                if (!hide) canvas.drawText(short(t), left - 6 * d, y + 4 * d, label)
            }
        }

        fun below(text: String, x: Float, align: Paint.Align = Paint.Align.CENTER) {
            label.textAlign = align
            canvas.drawText(text, x, h - 4 * d, label)
        }
    }

    private enum class Mark { LINE, DOTTED, BOX }

    /** Returns where the plot starts: below the legend, or the top on a very short widget. */
    private fun legend(vararg items: Triple<Mark, Int, String>): Float {
        if (h < 90 * d) return 6 * d
        var x = 0f
        val mid = 7 * d
        label.textAlign = Paint.Align.LEFT
        items.forEach { (mark, color, text) ->
            if (mark == Mark.BOX) {
                fill.color = color
                canvas.drawRoundRect(x, mid - 5 * d, x + 10 * d, mid + 5 * d, 2 * d, 2 * d, fill)
                x += 15 * d
            } else {
                line(color, mark == Mark.DOTTED)
                canvas.drawLine(x + d, mid, x + 15 * d, mid, stroke)
                x += 21 * d
            }
            canvas.drawText(text, x, mid + 4 * d, label)
            x += label.measureText(text) + 14 * d
        }
        return 24 * d
    }

    private fun line(color: Int, dotted: Boolean) {
        stroke.color = color
        stroke.strokeWidth = 2 * d
        stroke.pathEffect = if (dotted) DashPathEffect(floatArrayOf(0.5f * d, 5 * d), 0f) else null
    }

    private fun path(values: List<Long>, x: (Int) -> Float, y: (Long) -> Float) = Path().apply {
        values.forEachIndexed { i, v -> if (i == 0) moveTo(x(i), y(v)) else lineTo(x(i), y(v)) }
    }

    private fun dot(x: Float, y: Float) {
        fill.color = c.bg
        canvas.drawCircle(x, y, 6 * d, fill)
        fill.color = c.accent
        canvas.drawCircle(x, y, 4 * d, fill)
    }

    // ------------------------------------------------------------ charts

    private fun pace(p: Pace) {
        if (p.current.isEmpty()) return
        val top = legend(Triple(Mark.LINE, c.accent, p.label), Triple(Mark.DOTTED, c.muted, p.prevLabel))
        val all = p.current + p.previous
        val f = Frame(min(0L, all.min()), all.max(), top)
        val n = max(p.previous.size, max(p.current.size, 28))
        val x = { i: Int -> f.left + 4 * d + i / (n - 1f) * (f.right - f.left - 8 * d) }
        listOf(1, 8, 15, 22, 29).filter { it <= n }.forEach { f.below(it.toString(), x(it - 1)) }
        if (p.comparable) {
            line(c.muted, dotted = true)
            canvas.drawPath(path(p.previous, x, f::y), stroke)
        }
        line(c.accent, dotted = false)
        canvas.drawPath(path(p.current, x, f::y), stroke)
        dot(x(p.current.lastIndex), f.y(p.current.last()))
    }

    private fun months(list: List<MonthFlow>) {
        if (hide) {
            // Bar heights alone would show how much of the income is spent.
            label.textAlign = Paint.Align.LEFT
            canvas.drawText("Hidden while amounts are hidden.", 0f, 16 * d, label)
            return
        }
        val top = legend(Triple(Mark.BOX, c.pos, "Income"), Triple(Mark.BOX, c.accent, "Spent"))
        val all = list.flatMap { listOf(it.income, it.spent) }
        val f = Frame(min(0L, all.min()), max(0L, all.max()), top)
        val slot = (f.right - f.left) / list.size
        val bw = min(16 * d, slot * 0.36f)
        list.forEachIndexed { i, m ->
            val mid = f.left + slot * (i + 0.5f)
            bar(mid - bw - d, bw, f.y(0), f.y(m.income), c.pos)
            bar(mid + d, bw, f.y(0), f.y(m.spent), c.accent)
            if (slot > 28 * d || (list.lastIndex - i) % 2 == 0) f.below(m.label, mid)
        }
    }

    /** A bar from the baseline [y0] to [y1], rounded only at the far end. */
    private fun bar(x: Float, width: Float, y0: Float, y1: Float, color: Int) {
        if (abs(y1 - y0) < 0.5f) return
        val r = min(4 * d, min(width / 2, abs(y1 - y0)))
        val up = y1 < y0
        val radii = if (up) floatArrayOf(r, r, r, r, 0f, 0f, 0f, 0f) else floatArrayOf(0f, 0f, 0f, 0f, r, r, r, r)
        fill.color = color
        canvas.drawPath(Path().apply { addRoundRect(x, min(y0, y1), x + width, max(y0, y1), radii, Path.Direction.CW) }, fill)
    }

    private fun categories(all: List<CategoryChange>) {
        val top = legend(Triple(Mark.BOX, c.neg, "More than usual"), Triple(Mark.BOX, c.accent, "Less than usual"))
        // As many as fit, keeping the biggest changes.
        val fit = ((h - top) / (20 * d)).toInt().coerceAtLeast(1)
        val keep = all.sortedByDescending { abs(it.diff) }.take(fit).toSet()
        val list = all.filter { it in keep }
        if (list.isEmpty()) return
        val row = min(30 * d, (h - top) / list.size)
        val name = TextPaint(label).apply { textSize = 13 * d; color = c.text; textAlign = Paint.Align.LEFT }
        val amount = TextPaint(name).apply { textAlign = Paint.Align.RIGHT; typeface = Typeface.DEFAULT_BOLD }
        val texts = list.map { if (hide) Money.HIDDEN else (if (it.diff > 0) "+" else "") + Money.whole(it.diff) }
        val nameW = w * 0.36f
        val from = nameW + 8 * d
        val to = w - texts.maxOf { amount.measureText(it) } - 8 * d
        val zero = (from + to) / 2
        val biggest = list.maxOf { abs(it.diff) }.coerceAtLeast(1)
        list.forEachIndexed { i, ch ->
            val y = top + row * (i + 0.5f)
            canvas.drawText(TextUtils.ellipsize(ch.name, name, nameW, TextUtils.TruncateAt.END).toString(), 0f, y + 4.5f * d, name)
            canvas.drawText(texts[i], w, y + 4.5f * d, amount)
            val len = max(2 * d, abs(ch.diff).toFloat() / biggest * (to - from) / 2)
            val r = min(4 * d, len)
            val half = min(7 * d, row * 0.35f)
            fill.color = if (ch.diff > 0) c.neg else c.accent
            val p = Path()
            if (ch.diff > 0) p.addRoundRect(zero, y - half, zero + len, y + half, floatArrayOf(0f, 0f, r, r, r, r, 0f, 0f), Path.Direction.CW)
            else p.addRoundRect(zero - len, y - half, zero, y + half, floatArrayOf(r, r, 0f, 0f, 0f, 0f, r, r), Path.Direction.CW)
            canvas.drawPath(p, fill)
        }
        stroke.pathEffect = null
        stroke.strokeWidth = max(1f, d * 0.75f)
        stroke.color = c.base
        canvas.drawLine(zero, top, zero, top + row * list.size, stroke)
    }

    private fun netWorth(points: List<NetWorthPoint>) {
        if (points.size < 2) return
        val values = points.map { it.cents }
        val days = points.map { LocalDate.parse(it.date).toEpochDay() }
        val pad = maxOf((values.max() - values.min()) / 10, abs(values.max()) / 200, 100L)
        val f = Frame(values.min() - pad, values.max() + pad, 6 * d)
        val span = (days.last() - days.first()).coerceAtLeast(1).toFloat()
        val x = { i: Int -> f.left + 4 * d + (days[i] - days.first()) / span * (f.right - f.left - 8 * d) }
        val line = path(values, x, f::y)
        fill.color = (c.accent and 0x00FFFFFF) or 0x1F000000
        canvas.drawPath(Path(line).apply { lineTo(x(points.lastIndex), f.bottom); lineTo(x(0), f.bottom); close() }, fill)
        line(c.accent, dotted = false)
        canvas.drawPath(line, stroke)
        dot(x(points.lastIndex), f.y(values.last()))
        f.below(Dates.short(points.first().date), f.left, Paint.Align.LEFT)
        f.below("Today", f.right, Paint.Align.RIGHT)
    }
}
