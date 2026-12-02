export const annotationColors = [
  { name: 'red', hex: '#e24b46' },
  { name: 'green', hex: '#23834b', highlightKey: 'Shift+G' },
  { name: 'blue', hex: '#2672d9', highlightKey: 'Shift+B' },
  { name: 'yellow', hex: '#d8a600', highlightKey: 'Shift+Y' },
  { name: 'pink', hex: '#df6399', highlightKey: 'Shift+P' },
  { name: 'black', hex: '#252525' },
  { name: 'white', hex: '#ffffff' },
] as const;

export function isAnnotationColor(value: unknown) {
  return annotationColors.some(color => color.hex === value);
}
