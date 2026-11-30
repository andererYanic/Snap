// Liste zum Umsortieren per Drag & Drop: Griff rechts gedrückt halten und ziehen; die anderen
// Zeilen weichen aus. Für Bildschirmleser zusätzlich „Nach oben“/„Nach unten“.
import { useEffect } from 'react';
import { StyleSheet, View } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import Animated, { runOnJS, useAnimatedStyle, useSharedValue, withTiming, type SharedValue } from 'react-native-reanimated';
import { Icon, type IconName } from './Icon';
import { t } from './i18n';
import { Text } from './text';
import type { Theme } from './theme';
import { themed } from './ui';

export const SORT_ROW = 56;

export interface SortItem { key: string; label: string; icon: IconName }

/** Neue Reihenfolge, wenn Eintrag `from` an Stelle `to` gezogen wird. */
export function moveItem<T>(list: T[], from: number, to: number): T[] {
  const out = [...list];
  const [x] = out.splice(from, 1);
  out.splice(Math.max(0, Math.min(out.length, to)), 0, x);
  return out;
}

function Row({ item, index, count, pos, dragging, dy, theme, onMove }: {
  item: SortItem; index: number; count: number; pos: SharedValue<number[]>; dragging: SharedValue<number>; dy: SharedValue<number>;
  theme: Theme; onMove: (from: number, to: number) => void;
}) {
  const s = styles(theme);
  const pan = Gesture.Pan()
    .activateAfterLongPress(150)
    .onStart(() => {
      dragging.value = index;
      dy.value = 0;
    })
    .onUpdate((e) => {
      dy.value = e.translationY;
      // Ziel berechnen und die übrigen Zeilen ausweichen lassen
      const to = Math.max(0, Math.min(count - 1, Math.round(index + e.translationY / SORT_ROW)));
      const next: number[] = [];
      for (let i = 0; i < count; i++) {
        if (i === index) next.push(to);
        else if (index < to && i > index && i <= to) next.push(i - 1);
        else if (index > to && i < index && i >= to) next.push(i + 1);
        else next.push(i);
      }
      pos.value = next;
    })
    .onEnd((e) => {
      const to = Math.max(0, Math.min(count - 1, Math.round(index + e.translationY / SORT_ROW)));
      runOnJS(onMove)(index, to);
    })
    .onFinalize(() => {
      dragging.value = -1;
      dy.value = 0;
    });
  const style = useAnimatedStyle(() => {
    const on = dragging.value === index;
    return {
      top: on ? index * SORT_ROW + dy.value : withTiming((pos.value[index] ?? index) * SORT_ROW, { duration: 150 }),
      zIndex: on ? 2 : 1,
      elevation: on ? 6 : 0,
    };
  });
  return (
    <Animated.View
      style={[s.row, style]}
      accessible
      accessibilityLabel={item.label}
      accessibilityActions={[{ name: 'up', label: t('Nach oben') }, { name: 'down', label: t('Nach unten') }]}
      onAccessibilityAction={(e) => onMove(index, e.nativeEvent.actionName === 'up' ? index - 1 : index + 1)}
    >
      <Icon name={item.icon} size={22} color={theme.text2 as string} />
      <Text style={s.text}>{item.label}</Text>
      <GestureDetector gesture={pan}>
        <View style={s.handle} accessibilityLabel={t('Ziehen zum Verschieben')}>
          <Icon name="drag" size={22} color={theme.text3 as string} />
        </View>
      </GestureDetector>
    </Animated.View>
  );
}

export function SortableList({ items, theme, onChange }: { items: SortItem[]; theme: Theme; onChange: (keys: string[]) => void }) {
  const s = styles(theme);
  const pos = useSharedValue(items.map((_, i) => i));
  const dragging = useSharedValue(-1);
  const dy = useSharedValue(0);
  useEffect(() => {
    pos.value = items.map((_, i) => i);
  }, [items, pos]);
  const onMove = (from: number, to: number) => {
    if (to < 0 || to >= items.length || from === to) {
      pos.value = items.map((_, i) => i);
      return;
    }
    onChange(moveItem(items, from, to).map((x) => x.key));
  };
  return (
    <View style={[s.group, { height: items.length * SORT_ROW }]}>
      {items.map((it, i) => (
        <Row key={it.key} item={it} index={i} count={items.length} pos={pos} dragging={dragging} dy={dy} theme={theme} onMove={onMove} />
      ))}
    </View>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    group: { borderRadius: 12, backgroundColor: th.surface, overflow: 'hidden' },
    row: {
      position: 'absolute', left: 0, right: 0, height: SORT_ROW, flexDirection: 'row', alignItems: 'center', gap: 16,
      paddingLeft: 16, backgroundColor: th.surface, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: th.line,
    },
    text: { flex: 1, color: th.text, fontSize: 15 },
    handle: { width: 56, height: SORT_ROW, justifyContent: 'center', alignItems: 'center' },
  }),
);
