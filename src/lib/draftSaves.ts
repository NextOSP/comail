// One composer can autosave, save on close, or save before sending.
// The backend may assign a new ID on the first save or when switching accounts.
export class DraftSaves {
  private revision = 0;
  private savedRevision = 0;
  pending: Promise<number> | null = null;

  constructor(public id: number | null) {}

  get dirty() {
    return this.revision !== this.savedRevision;
  }

  markDirty() {
    this.revision++;
  }

  save(write: (draftId: number | null) => Promise<number>): Promise<number> {
    const revision = this.revision;
    const run = async () => {
      this.id = await write(this.id);
      this.savedRevision = revision;
      return this.id;
    };
    const request = this.pending ? this.pending.then(run, run) : run();
    this.pending = request;
    return request.finally(() => {
      if (this.pending === request) this.pending = null;
    });
  }
}
