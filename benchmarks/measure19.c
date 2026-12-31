// Launch from a tiny parent so fork-time Python memory cannot dominate max RSS.
#include <sys/wait.h>
#include <sys/resource.h>
#include <stdio.h>
#include <unistd.h>
#include <time.h>
int main(int argc,char **argv){
 if(argc<3)return 2;
 struct timespec a,b;
 clock_gettime(CLOCK_MONOTONIC,&a);
 pid_t pid=fork();
 if(pid<0)return 3;
 if(!pid){execvp(argv[2],argv+2);_exit(127);}
 int status; struct rusage u;
 if(wait4(pid,&status,0,&u)<0||!WIFEXITED(status)||WEXITSTATUS(status))return 4;
 clock_gettime(CLOCK_MONOTONIC,&b);
 FILE *f=fopen(argv[1],"w");if(!f)return 5;
 double cpu=u.ru_utime.tv_sec+u.ru_stime.tv_sec+(u.ru_utime.tv_usec+u.ru_stime.tv_usec)*1e-6;
 fprintf(f,"%.9f %ld %.9f\n",b.tv_sec-a.tv_sec+(b.tv_nsec-a.tv_nsec)*1e-9,u.ru_maxrss,cpu);
 return fclose(f)!=0;
}
