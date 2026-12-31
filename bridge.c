#include <mupdf/fitz.h>
#include <mupdf/pdf.h>
#include <stdio.h>
// Only the optional compatibility backend links MuPDF.
int read_compat(const char *name,void *pages,void (*send)(void*,const unsigned char*,size_t),char *error){
 fz_context *c=fz_new_context(NULL,NULL,64<<20);
 if(!c){snprintf(error,512,"allocation failed");return 0;}
 fz_document *d=NULL;fz_stext_page *page=NULL;fz_buffer *b=NULL;
 fz_page *src=NULL;fz_device *dev=NULL;fz_var(src);fz_var(dev);
 fz_var(d);fz_var(page);fz_var(b);
 fz_try(c){
 d=(fz_document*)pdf_open_document(c,name);
 if(fz_needs_password(c,d))fz_throw(c,FZ_ERROR_GENERIC,"password needed");
 fz_stext_options opts={0};
 opts.flags=FZ_STEXT_PRESERVE_LIGATURES|FZ_STEXT_PRESERVE_WHITESPACE|FZ_STEXT_CLIP|FZ_STEXT_USE_CID_FOR_UNKNOWN_UNICODE;
 int count=fz_count_pages(c,d);
 for(int i=0;i<count;i++){
 src=fz_load_page(c,d,i);
 page=fz_new_stext_page(c,fz_bound_page(c,src));
 dev=fz_new_stext_device(c,page,&opts);
 fz_run_page(c,src,dev,fz_identity,NULL);
 fz_close_device(c,dev);
 fz_drop_device(c,dev);dev=NULL;
 fz_drop_page(c,src);src=NULL;
 b=fz_new_buffer(c,4096);
 for(fz_stext_block *block=page->first_block;block;block=block->next){
 if(block->type!=FZ_STEXT_BLOCK_TEXT)continue;
 for(fz_stext_line *line=block->u.t.first_line;line;line=line->next){
 int last=0;
 for(fz_stext_char *ch=line->first_char;ch;ch=ch->next){
 last=ch->c;
 if(last>=0 && last<128)fz_append_byte(c,b,last);
 else fz_append_rune(c,b,last);
 }
 if(last>0 && last!=10)fz_append_byte(c,b,10);
 }}
 unsigned char *data;
 size_t len=fz_buffer_storage(c,b,&data);
 send(pages,data,len);
 fz_drop_buffer(c,b);b=NULL;
 fz_drop_stext_page(c,page);page=NULL;
 }}
 fz_always(c){fz_drop_device(c,dev);fz_drop_page(c,src);fz_drop_buffer(c,b);fz_drop_stext_page(c,page);fz_drop_document(c,d);}
 fz_catch(c){snprintf(error,512,"%s",fz_caught_message(c));fz_report_error(c);fz_drop_context(c);return 0;}
 fz_drop_context(c);return 1;
}
