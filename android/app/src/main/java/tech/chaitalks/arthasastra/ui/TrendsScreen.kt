package tech.chaitalks.arthasastra.ui

import android.appwidget.AppWidgetManager
import android.os.Bundle
import android.widget.FrameLayout
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import tech.chaitalks.arthasastra.chart.ChartColors
import tech.chaitalks.arthasastra.chart.ChartKind
import tech.chaitalks.arthasastra.chart.ChartPainter
import tech.chaitalks.arthasastra.data.Pace
import tech.chaitalks.arthasastra.data.Trends
import tech.chaitalks.arthasastra.widget.Widgets

@Composable
private fun chartColors(): ChartColors {
    val c = LocalArtha.current
    return ChartColors(
        bg = c.bg.toArgb(), text = c.text.toArgb(), muted = c.muted.toArgb(), grid = c.line.toArgb(),
        base = c.fieldLine.toArgb(), accent = c.accent.toArgb(), pos = c.pos.toArgb(), neg = c.neg.toArgb(),
    )
}

/** One chart at full width, 200dp tall. */
@Composable
fun Chart(kind: ChartKind, trends: Trends, description: String) {
    val colors = chartColors()
    val hide = LocalModel.current.amountsHidden
    Canvas(Modifier.fillMaxWidth().height(200.dp).semantics { contentDescription = description }) {
        drawIntoCanvas { ChartPainter(it.nativeCanvas, size.width, size.height, density, colors, hide).draw(kind, trends) }
    }
}

/** The pace chart on Home, for whichever month is open. */
@Composable
fun PaceCard(p: Pace, isCurrent: Boolean) {
    val c = LocalArtha.current
    val note = ChartKind.paceNote(p, isCurrent, LocalModel.current.amountsHidden)
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
        Text(note, color = c.muted, fontSize = 14.sp)
        Spacer(Modifier.height(10.dp))
        Chart(ChartKind.PACE, Trends(p, emptyList(), null, emptyList(), emptyList(), ""), "Spending pace. $note")
    }
}

/** Every chart; each one is also a home-screen widget. */
@Composable
fun TrendsScreen() {
    val nav = LocalNav.current
    val c = LocalArtha.current
    val loader = rememberLoader(Unit) { it.trends() }
    val hide = LocalModel.current.amountsHidden
    Column(Modifier.fillMaxSize()) {
        BackHeader("Trends", onBack = { nav.back() })
        LoaderBox(loader) { t ->
            LazyColumn(Modifier.fillMaxSize()) {
                items(ChartKind.entries) { kind ->
                    val has = kind.hasData(t)
                    SectionTitle(kind.title, kind.headline(t, hide))
                    if (!has) {
                        EmptyView(kind.empty)
                    } else {
                        Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp)) {
                            Text(kind.note(t, hide), color = c.muted, fontSize = 14.sp)
                            Spacer(Modifier.height(10.dp))
                            Chart(kind, t, "${kind.title}. ${kind.note(t, hide)}")
                        }
                    }
                    HorizontalDivider(color = c.line)
                }
                item {
                    Text(
                        "Each chart is also a widget: long-press your home screen, tap Widgets and find Arthaśāstṛ.",
                        color = c.muted, fontSize = 13.sp, modifier = Modifier.padding(16.dp),
                    )
                }
            }
        }
    }
}

/**
 * Debug builds only: the chart widgets exactly as the home screen gets them,
 * at a normal and a small size, for the README screenshots.
 */
@Composable
fun WidgetPreviewScreen() {
    val hide = LocalModel.current.amountsHidden
    val loader = rememberLoader(Unit) { it.widget() }
    LoaderBox(loader) { data ->
        LazyColumn(Modifier.fillMaxSize().padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            items(ChartKind.entries.map { it to (340 to 190) } + ChartKind.entries.map { it to (190 to 140) }) { (kind, size) ->
                val (w, h) = size
                AndroidView(
                    factory = { FrameLayout(it) },
                    modifier = Modifier.size(w.dp, h.dp),
                    update = { box ->
                        val options = Bundle().apply {
                            putInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, w)
                            putInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, h)
                        }
                        box.removeAllViews()
                        box.addView(Widgets.chartViews(box.context, kind, data, null, options, hide).apply(box.context, box))
                    },
                )
            }
        }
    }
}
