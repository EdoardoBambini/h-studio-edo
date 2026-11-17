import {describe, expect, it} from 'vitest';
import {attachmentPreviewKind, attachmentType, fileManagerLabel, isFileRevealClick} from './chatAttachments';
import {messageArtifacts} from './messageArtifacts';
const id = '12345678-1234-1234-1234-123456789abc';
describe('attachment presentation', () => {
  it('uses Command on macOS and Control on Windows/Linux to reveal files', () => {
    for (const platform of ['MacIntel', 'Win32', 'Linux x86_64']) {
      expect(isFileRevealClick({metaKey:true,ctrlKey:false}, platform)).toBe(platform === 'MacIntel');
      expect(isFileRevealClick({metaKey:false,ctrlKey:true}, platform)).toBe(platform !== 'MacIntel');
      expect(isFileRevealClick({metaKey:false,ctrlKey:false}, platform)).toBe(false);
    }
    expect(fileManagerLabel('MacIntel')).toBe('Show in Finder');
    expect(fileManagerLabel('Win32')).toBe('Show in File Explorer');
    expect(fileManagerLabel('Linux')).toBe('Show in file manager');
  });
  it('uses concise extensions and MIME fallback', () => {
    expect(attachmentType('Photo.JPEG')).toBe('JPG'); expect(attachmentType('report.pdf')).toBe('PDF');
    expect(attachmentType('file', 'image/png')).toBe('PNG'); expect(attachmentType('file')).toBe('File');
  });
  it('never previews HTML or SVG as active documents', () => {
    expect(attachmentPreviewKind('image/svg+xml', 'drawing.svg')).toBe('text');
    expect(attachmentPreviewKind('text/html', 'page.html')).toBe('text');
    expect(attachmentPreviewKind('application/pdf', 'report.pdf')).toBe('pdf');
    expect(attachmentPreviewKind('image/png', 'photo.png')).toBe('image');
    expect(attachmentPreviewKind('application/octet-stream', 'phone.heic')).toBe('image');
    expect(attachmentPreviewKind('application/octet-stream', 'archive.zip')).toBe('file');
  });
  it('moves actual Markdown files without touching code examples', () => {
    const reference = `![Result](hstudio-artifact:${id})`;
    const result = messageArtifacts(`A result.\n\n${reference}\n\n\`\`\`md\n${reference}\n\`\`\``);
    expect(result.artifacts).toEqual([{id, alt:'Result'}]);
    expect(result.content).toContain('```md\n'+reference); expect(result.content).not.toContain('A result.\n\n'+reference);
    expect(messageArtifacts('`'+reference+'`').artifacts).toEqual([]);
  });
  it('deduplicates files and ignores foreign or malformed URLs', () => {
    expect(messageArtifacts(`[One](hstudio-artifact:${id}) [Two](hstudio-artifact:${id})`).artifacts).toEqual([{id,fileName:'Two'}]);
    expect(messageArtifacts('[Link](https://example.com/file) ![Fake](hstudio-artifact:invalid)').artifacts).toEqual([]);
  });
  it('moves reference-style file and image nodes too', () => {
    const result = messageArtifacts(`[Download report][file]\n\n[file]: hstudio-artifact:${id}`);
    expect(result.artifacts).toEqual([{id,fileName:'Download report'}]);
    expect(result.content).not.toContain('[Download report][file]');
    expect(messageArtifacts(`![Photo][image]\n\n[image]: hstudio-artifact:${id}`).artifacts).toEqual([{id,alt:'Photo'}]);
  });
});
