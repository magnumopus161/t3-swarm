import styles from '../../styles/app.module.css';

interface MentionChipProps {
  name: string;
  onFilter?(name: string): void;
  onFocusGraph?(name: string): void;
}

export function MentionChip({ name, onFilter, onFocusGraph }: MentionChipProps) {
  const handleClick = (e: MouseEvent) => {
    e.stopPropagation();
    if (e.shiftKey && onFocusGraph && name !== 'all') {
      onFocusGraph(name);
      return;
    }
    if (onFilter) {
      onFilter(name);
    } else if (onFocusGraph && name !== 'all') {
      onFocusGraph(name);
    }
  };

  return (
    <button
      type="button"
      class={styles.mentionChip}
      onClick={handleClick}
      title={
        name === 'all'
          ? 'Filter board posts mentioning @all'
          : `Click: filter @${name} · Shift+click: focus on Graph`
      }
    >
      @{name}
    </button>
  );
}
